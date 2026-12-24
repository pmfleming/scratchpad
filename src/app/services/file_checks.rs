//! Asks the disk for the state of open files without a slow disk holding the
//! window.
//!
//! An answer usually takes microseconds, so the window waits for it a moment
//! and goes on as if it had looked itself. A later answer is kept until the
//! window comes round to it; until one is in, no other question waits.
use crate::app::app_state::DeferredSave;
use crate::app::domain::{BufferId, DiskFileState};
use crate::app::services::file_service::FileService;
use crate::app::services::repaint::RepaintSignal;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use std::{io, thread};

/// How long the window waits for answers in each [`PATIENCE_WINDOW`]: about a
/// frame.
const PATIENCE: Duration = Duration::from_millis(15);
const PATIENCE_WINDOW: Duration = Duration::from_millis(100);
/// A file on a disk that does not answer keeps a thread; files on other disks
/// get theirs.
const MAX_THREADS: usize = 4;

type DiskAnswer = io::Result<DiskFileState>;

struct Question {
    id: u64,
    path: PathBuf,
}

/// A question whose answer comes later.
pub(crate) struct LateCheck {
    id: u64,
    pub(crate) path: PathBuf,
    /// The state the document had from the disk when this was asked.
    pub(crate) known: Option<DiskFileState>,
    pub(crate) asked: Instant,
    /// Asked for again since; the answer may be from before that.
    again: bool,
    /// The save that goes on after the answer.
    pub(crate) save: Option<DeferredSave>,
}

impl LateCheck {
    /// Whether the answer says nothing about the file at `path`, whose document
    /// has `known` from the disk by now.
    pub(crate) fn is_outdated(&self, path: &Path, known: Option<&DiskFileState>) -> bool {
        self.again || self.path != path || self.known.as_ref() != known
    }
}

pub(crate) struct FileChecks {
    threads: Arc<Threads>,
    answer_tx: Sender<(u64, DiskAnswer)>,
    answer_rx: Receiver<(u64, DiskAnswer)>,
    late: HashMap<BufferId, LateCheck>,
    next_id: u64,
    patience: Duration,
    /// When the current [`PATIENCE_WINDOW`] began and what was waited in it.
    waited: (Instant, Duration),
}

impl FileChecks {
    pub(crate) fn new(repaint: RepaintSignal) -> Self {
        let (answer_tx, answer_rx) = mpsc::channel();
        Self {
            threads: Arc::new(Threads {
                repaint,
                ..Threads::default()
            }),
            answer_tx,
            answer_rx,
            late: HashMap::new(),
            next_id: 0,
            // A busy test machine must not turn an answer into a late one.
            patience: if cfg!(test) {
                Duration::from_secs(10)
            } else {
                PATIENCE
            },
            waited: (Instant::now(), Duration::ZERO),
        }
    }

    /// The state of `path` now, or `None` when the answer comes later.
    pub(crate) fn ask(
        &mut self,
        buffer: BufferId,
        path: &Path,
        known: Option<DiskFileState>,
    ) -> Option<DiskAnswer> {
        if let Some(check) = self.late.get_mut(&buffer) {
            check.again = true;
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        let patience = self.patience_left();
        let waits = !patience.is_zero();
        self.threads.window_waits.store(waits, Ordering::SeqCst);
        let question = Question {
            id,
            path: path.to_path_buf(),
        };
        if !self.threads.take(question, &self.answer_tx) {
            self.threads.window_waits.store(false, Ordering::SeqCst);
            return Some(FileService::read_disk_state(path));
        }
        let answer = waits.then(|| self.wait_for(id, patience)).flatten();
        if answer.is_none() {
            let check = LateCheck {
                id,
                path: path.to_path_buf(),
                known,
                asked: Instant::now(),
                again: false,
                save: None,
            };
            self.late.insert(buffer, check);
        }
        answer
    }

    fn patience_left(&mut self) -> Duration {
        if !self.late.is_empty() {
            return Duration::ZERO;
        }
        let (began, waited) = &mut self.waited;
        if began.elapsed() >= PATIENCE_WINDOW {
            (*began, *waited) = (Instant::now(), Duration::ZERO);
        }
        self.patience.saturating_sub(*waited)
    }

    /// Answers of other questions met here belong to checks that were replaced.
    fn wait_for(&mut self, id: u64, patience: Duration) -> Option<DiskAnswer> {
        let began = Instant::now();
        let mut answer = None;
        while let Ok((answered, state)) = self
            .answer_rx
            .recv_timeout(patience.saturating_sub(began.elapsed()))
        {
            if answered == id {
                answer = Some(state);
                break;
            }
        }
        self.waited.1 += began.elapsed();
        self.threads.window_waits.store(false, Ordering::SeqCst);
        // An answer sent just before that asked for no frame.
        answer.or_else(|| {
            let mut sent = self.answer_rx.try_iter();
            sent.find_map(|(answered, state)| (answered == id).then_some(state))
        })
    }

    /// The next late check that has its answer.
    pub(crate) fn next_answered(&mut self) -> Option<(BufferId, LateCheck, DiskAnswer)> {
        while !self.late.is_empty() {
            let (id, answer) = self.answer_rx.try_recv().ok()?;
            let asked = self.late.iter().find(|(_, check)| check.id == id);
            if let Some(buffer) = asked.map(|(buffer, _)| *buffer) {
                return self
                    .late
                    .remove(&buffer)
                    .map(|check| (buffer, check, answer));
            }
        }
        None
    }

    /// Has `save` go on after the late check of `buffer`, if there is one.
    pub(crate) fn defer_save(&mut self, buffer: BufferId, save: &DeferredSave) -> bool {
        let check = self.late.get_mut(&buffer);
        check.map(|check| check.save = Some(save.clone())).is_some()
    }

    /// The checks without an answer yet.
    pub(crate) fn late(&self) -> impl ExactSizeIterator<Item = &LateCheck> {
        self.late.values()
    }

    /// Has every answer come late until the returned lock is dropped.
    #[cfg(test)]
    pub(crate) fn hold_answers_for_test(&mut self) -> Arc<std::sync::RwLock<()>> {
        self.patience = Duration::from_millis(1);
        Arc::clone(&self.threads.answers)
    }
}

impl Drop for FileChecks {
    fn drop(&mut self) {
        self.threads.queue().closed = true;
        self.threads.wake.notify_all();
    }
}

#[derive(Default)]
struct Threads {
    queue: Mutex<Queue>,
    wake: Condvar,
    /// The window takes the next answer itself and needs no frame for it.
    window_waits: AtomicBool,
    repaint: RepaintSignal,
    /// The disk answers nothing while a test holds this for writing.
    #[cfg(test)]
    answers: Arc<std::sync::RwLock<()>>,
}

#[derive(Default)]
struct Queue {
    questions: VecDeque<Question>,
    threads: usize,
    idle: usize,
    closed: bool,
}

impl Threads {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Hands `question` to a thread; `false` when there is none.
    fn take(self: &Arc<Self>, question: Question, answers: &Sender<(u64, DiskAnswer)>) -> bool {
        let mut queue = self.queue();
        queue.questions.push_back(question);
        if queue.questions.len() > queue.idle && queue.threads < MAX_THREADS {
            let (threads, answers) = (Arc::clone(self), answers.clone());
            let spawned = thread::Builder::new()
                .name("file-check".into())
                .spawn(move || threads.serve(&answers));
            if spawned.is_ok() {
                queue.threads += 1;
            } else if queue.threads == 0 {
                queue.questions.clear();
                return false;
            }
        }
        drop(queue);
        self.wake.notify_one();
        true
    }

    fn serve(&self, answers: &Sender<(u64, DiskAnswer)>) {
        while let Some(question) = self.next_question() {
            #[cfg(test)]
            let _answers = self.answers.read();
            let state = FileService::read_disk_state(&question.path);
            if answers.send((question.id, state)).is_err() {
                return;
            }
            if !self.window_waits.load(Ordering::SeqCst) {
                self.repaint.notify();
            }
        }
    }

    fn next_question(&self) -> Option<Question> {
        let mut queue = self.queue();
        loop {
            if queue.closed {
                return None;
            }
            if let Some(question) = queue.questions.pop_front() {
                return Some(question);
            }
            queue.idle += 1;
            queue = self
                .wake
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
            queue.idle -= 1;
        }
    }
}
