//! Asynchronous, nonrecursive directory invalidation hints backed by inotify.
//!
//! Notifications tell the caller to recheck disk state; they are not a complete
//! file-operation log and do not contain file contents. See [`FileWatchService`]
//! for startup, root replacement and shutdown semantics.

use rustix::fd::AsFd;
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, Reader, WatchFlags};
use rustix::io::Errno;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::mem::MaybeUninit;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

/// A disk-state invalidation hint or a watcher failure.
#[derive(Clone, Debug)]
pub enum FileWatchEvent {
    /// Recheck files in this watched directory, not just a particular filename.
    ///
    /// Events may be repeated or coalesced. Queue overflow also invalidates all
    /// currently watched directories, so this is not proof of a specific edit.
    DirectoryChanged(
        /// The watched directory whose disk state should be rechecked.
        PathBuf,
    ),
    /// A watch could not be installed, or the worker could not start or continue.
    ///
    /// Missing-root failures are retried, with repeated errors suppressed until
    /// recovery or removal from the desired roots. Worker failures are not
    /// automatically restarted by this service instance.
    WatchError {
        /// The failed root, or `None` for a worker-wide startup/read failure.
        path: Option<PathBuf>,
        /// A human-readable error, not a stable machine-readable error code.
        message: String,
    },
}

enum WatchCommand {
    SetDirectories(BTreeSet<PathBuf>),
    Stop,
}

/// Owns a background worker that watches the desired directory roots.
///
/// Root updates and notifications are asynchronous. Callers must verify disk
/// state themselves and must not infer successful startup or complete event
/// delivery from an empty event queue. Dropping the service requests shutdown
/// without joining the worker; queued events are then discarded.
///
/// ```
/// use linux_file_watch::{FileWatchEvent, FileWatchService};
/// use std::collections::BTreeSet;
///
/// let mut watcher = FileWatchService::new(|| {});
/// watcher.set_watched_directories(BTreeSet::new());
/// for event in watcher.drain_events() {
///     match event {
///         FileWatchEvent::DirectoryChanged(directory) => {
///             // Schedule disk-state checks for files in this directory.
///             let _ = directory;
///         }
///         FileWatchEvent::WatchError { path, message } => {
///             eprintln!("{path:?}: {message}");
///         }
///     }
/// }
/// ```
pub struct FileWatchService {
    command_tx: Sender<WatchCommand>,
    event_rx: Receiver<FileWatchEvent>,
    watched_dirs: BTreeSet<PathBuf>,
}

impl FileWatchService {
    /// Starts an initially rootless watcher without waiting for worker startup.
    ///
    /// Thread-creation and inotify-startup failures are delivered as
    /// [`FileWatchEvent::WatchError`] with no path through [`Self::drain_events`],
    /// rather than returned from this constructor.
    ///
    /// `wake` is called on the worker thread each time events were queued.
    #[must_use]
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let startup_errors = event_tx.clone();
        let spawned = std::thread::Builder::new()
            .name("scratchpad-file-watch".to_owned())
            .spawn(move || {
                if let Err(error) = linux_watch_loop(command_rx, &event_tx, &wake) {
                    report_error(&event_tx, None, error);
                    wake();
                }
            });
        if let Err(error) = spawned {
            report_error(&startup_errors, None, error);
        }
        Self {
            command_tx,
            event_rx,
            watched_dirs: BTreeSet::new(),
        }
    }

    /// Replaces, rather than appends to, the desired nonrecursive watch roots.
    ///
    /// An identical set is a no-op. Returning does not acknowledge installation:
    /// the worker applies the update asynchronously and retries missing roots.
    /// Events already queued for removed roots may still be drained afterward.
    pub fn set_watched_directories(&mut self, dirs: BTreeSet<PathBuf>) {
        if self.watched_dirs != dirs {
            let _ = self
                .command_tx
                .send(WatchCommand::SetDirectories(dirs.clone()));
            self.watched_dirs = dirs;
        }
    }

    /// Removes and returns queued events without waiting for a new event.
    ///
    /// An empty result is not a worker-health or disk-freshness guarantee. Future
    /// changes and asynchronous installation errors may arrive on a later call.
    pub fn drain_events(&mut self) -> Vec<FileWatchEvent> {
        self.event_rx.try_iter().collect()
    }
}

impl Drop for FileWatchService {
    fn drop(&mut self) {
        let _ = self.command_tx.send(WatchCommand::Stop);
    }
}

const WATCH_FLAGS: WatchFlags = WatchFlags::MODIFY
    .union(WatchFlags::ATTRIB)
    .union(WatchFlags::CLOSE_WRITE)
    .union(WatchFlags::MOVED_FROM)
    .union(WatchFlags::MOVED_TO)
    .union(WatchFlags::CREATE)
    .union(WatchFlags::DELETE)
    .union(WatchFlags::DELETE_SELF)
    .union(WatchFlags::MOVE_SELF);
const INVALIDATED: ReadFlags = ReadFlags::IGNORED
    .union(ReadFlags::DELETE_SELF)
    .union(ReadFlags::MOVE_SELF)
    .union(ReadFlags::UNMOUNT);

/// How often the worker looks for changes and for missing directories.
const TICK: Duration = Duration::from_millis(250);
/// A try to watch the missing directories is followed by a rest this many times
/// as long: a server that does not answer holds up the news of all the others.
const REST: u32 = 10;

#[derive(Default)]
struct Watches {
    by_wd: HashMap<i32, PathBuf>,
    desired: BTreeSet<PathBuf>,
    reported_failures: BTreeSet<PathBuf>,
    /// Directories that could not be watched, or no longer are. They count as
    /// changed once they are watched.
    lost: BTreeSet<PathBuf>,
    changed: BTreeSet<PathBuf>,
    errors: Vec<(PathBuf, Errno)>,
}

impl Watches {
    fn configure(&mut self, fd: impl AsFd, dirs: BTreeSet<PathBuf>) {
        self.desired = dirs;
        self.by_wd.retain(|wd, dir| {
            if self.desired.contains(dir) {
                return true;
            }
            let _ = inotify::remove_watch(&fd, *wd);
            false
        });
        for known in [&mut self.reported_failures, &mut self.lost] {
            known.retain(|dir| self.desired.contains(dir));
        }
    }

    fn retry_missing(&mut self, fd: impl AsFd) {
        // Borrow paths during discovery; clone only when a new watch/error owns one.
        let missing: Vec<_> = {
            let watched: HashSet<_> = self.by_wd.values().collect();
            self.desired
                .iter()
                .filter(|dir| !watched.contains(dir))
                .collect()
        };
        for dir in missing {
            match inotify::add_watch(&fd, dir, WATCH_FLAGS) {
                Ok(wd) => {
                    self.by_wd.insert(wd, dir.clone());
                    self.reported_failures.remove(dir);
                    // What happened to it in the meantime is not known.
                    self.changed.extend(self.lost.take(dir));
                }
                Err(error) => {
                    self.lost.insert(dir.clone());
                    if self.reported_failures.insert(dir.clone()) {
                        self.errors.push((dir.clone(), error));
                    }
                }
            }
        }
    }

    fn dispatch(&mut self, wd: i32, mask: ReadFlags) {
        if mask.contains(ReadFlags::QUEUE_OVERFLOW) {
            self.changed.extend(self.by_wd.values().cloned());
        } else if mask
            .intersects(ReadFlags::from_bits_retain(WATCH_FLAGS.bits()) | ReadFlags::UNMOUNT)
            && let Some(dir) = self.by_wd.get(&wd)
            && !self.changed.contains(dir)
        {
            self.changed.insert(dir.clone());
        }
        if mask.intersects(INVALIDATED) {
            self.lost.extend(self.by_wd.remove(&wd));
        }
    }

    fn drain(&mut self, reader: &mut Reader<'_, impl AsFd>) -> Result<(), Errno> {
        loop {
            match reader.next() {
                Ok(event) => self.dispatch(event.wd(), event.events()),
                Err(Errno::INTR) => continue,
                Err(Errno::AGAIN) => return Ok(()),
                Err(error) => return Err(error),
            }
        }
    }

    /// What to report since the last call: each directory at most once.
    fn take_events(&mut self) -> impl Iterator<Item = FileWatchEvent> + use<> {
        let errors = std::mem::take(&mut self.errors).into_iter();
        let changed = std::mem::take(&mut self.changed).into_iter();
        errors
            .map(|(path, error)| FileWatchEvent::WatchError {
                path: Some(path),
                message: error.to_string(),
            })
            .chain(changed.map(FileWatchEvent::DirectoryChanged))
    }
}

fn linux_watch_loop(
    commands: Receiver<WatchCommand>,
    events: &Sender<FileWatchEvent>,
    wake: &impl Fn(),
) -> Result<(), Errno> {
    let fd = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
    // Reader owns initialization/alignment checks; no application-side FFI or casts.
    let mut buffer = [MaybeUninit::uninit(); 16 * 1024];
    let mut reader = Reader::new(&fd, &mut buffer);
    let mut watches = Watches::default();
    let mut retry_at = Instant::now();
    loop {
        match commands.recv_timeout(TICK) {
            Ok(WatchCommand::SetDirectories(dirs)) => {
                watches.configure(&fd, dirs);
                retry_at = Instant::now();
            }
            Ok(WatchCommand::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let started = Instant::now();
        if started >= retry_at {
            watches.retry_missing(&fd);
            retry_at = Instant::now() + started.elapsed() * REST;
        }
        watches.drain(&mut reader)?;
        if queue(watches.take_events(), events) {
            wake();
        }
    }
}

/// Whether there was anything to queue, for a caller that still listens.
fn queue(news: impl Iterator<Item = FileWatchEvent>, events: &Sender<FileWatchEvent>) -> bool {
    news.filter_map(|event| events.send(event).ok()).count() > 0
}

fn report_error(
    events: &Sender<FileWatchEvent>,
    path: Option<PathBuf>,
    error: impl std::fmt::Display,
) {
    let _ = events.send(FileWatchEvent::WatchError {
        path,
        message: error.to_string(),
    });
}

#[cfg(test)]
mod tests {
    use super::{CreateFlags, FileWatchEvent, FileWatchService, ReadFlags, TICK, Watches, inotify};
    use std::assert_matches;
    use std::{
        collections::BTreeSet,
        fs,
        path::Path,
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    #[test]
    fn watcher_reports_changes_recovers_recreated_directories_and_replaces_roots() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("watched");
        fs::create_dir(&dir).unwrap();
        let mut service = FileWatchService::new(|| {});
        service.set_watched_directories(BTreeSet::from([dir.clone()]));
        wait_for(
            &mut service,
            || {
                fs::write(dir.join("probe"), "initial").unwrap();
            },
            |event| changed(event, &dir),
        );
        fs::remove_dir_all(&dir).unwrap();
        wait_for(
            &mut service,
            || {},
            |event| matches!(event, FileWatchEvent::WatchError { path: Some(path), .. } if path == &dir),
        );
        fs::create_dir(&dir).unwrap();
        // Found without a change inside it.
        wait_for(&mut service, || {}, |event| changed(event, &dir));
        wait_for(
            &mut service,
            || {
                fs::write(dir.join("probe"), "recreated").unwrap();
            },
            |event| changed(event, &dir),
        );
        service.set_watched_directories(BTreeSet::from([root.path().to_owned()]));
        wait_for(
            &mut service,
            || {
                fs::write(root.path().join("other"), "replacement").unwrap();
            },
            |event| changed(event, root.path()),
        );
    }

    #[test]
    fn overflow_invalidation_and_missing_path_errors_preserve_watch_contract() {
        let root = tempfile::tempdir().unwrap();
        let fd = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).unwrap();
        let mut watches = Watches::default();
        let missing = root.path().join("missing");
        watches.configure(
            &fd,
            BTreeSet::from([root.path().to_owned(), missing.clone()]),
        );
        watches.retry_missing(&fd);
        let told: Vec<_> = watches.take_events().collect();
        assert_matches!(&told[..], [FileWatchEvent::WatchError { path: Some(path), .. }] if *path == missing);
        watches.retry_missing(&fd);
        assert_eq!(
            watches.take_events().count(),
            0,
            "missing path failures must not flood the UI"
        );
        let wd = *watches.by_wd.keys().next().unwrap();
        watches.dispatch(wd, ReadFlags::ACCESS);
        assert_eq!(watches.take_events().count(), 0);
        watches.dispatch(-1, ReadFlags::QUEUE_OVERFLOW);
        assert!(only_change(&mut watches, root.path()));
        for _ in 0..3 {
            watches.dispatch(wd, ReadFlags::MODIFY);
        }
        assert!(
            only_change(&mut watches, root.path()),
            "told more than once"
        );
        watches.dispatch(wd, ReadFlags::IGNORED);
        assert!(watches.by_wd.is_empty());
        watches.retry_missing(&fd);
        assert_eq!(watches.by_wd.len(), 1);
        assert!(only_change(&mut watches, root.path()), "found again");
        watches.configure(&fd, BTreeSet::new());
        assert!(watches.by_wd.is_empty());
        assert!(watches.reported_failures.is_empty());
    }

    #[test]
    fn caller_is_woken_once_events_are_there() {
        let root = tempfile::tempdir().unwrap();
        let (woken, wakes) = mpsc::channel();
        let mut service = FileWatchService::new(move || woken.send(()).unwrap());
        service.set_watched_directories(BTreeSet::from([root.path().join("missing")]));
        let patience = Duration::from_secs(3);
        assert!(wakes.recv_timeout(patience).is_ok(), "not woken");
        assert_eq!(service.drain_events().len(), 1);
        assert!(wakes.recv_timeout(TICK * 2).is_err(), "woken for nothing");
    }

    fn only_change(watches: &mut Watches, dir: &Path) -> bool {
        let events: Vec<_> = watches.take_events().collect();
        matches!(&events[..], [event] if changed(event, dir))
    }

    fn changed(event: &FileWatchEvent, dir: &Path) -> bool {
        matches!(event, FileWatchEvent::DirectoryChanged(path) if path == dir)
    }

    fn wait_for(
        service: &mut FileWatchService,
        mut trigger: impl FnMut(),
        matches: impl Fn(&FileWatchEvent) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            trigger();
            if service.drain_events().iter().any(&matches) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "watcher did not deliver expected event"
            );
            thread::sleep(Duration::from_millis(50));
        }
    }
}
