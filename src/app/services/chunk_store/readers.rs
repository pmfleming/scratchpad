//! Dedicated bounded readers. A panic disconnects replies instead of unwinding a caller.
use super::disk_waits::{DiskWaits, OutstandingRead, SHOWN_AFTER};
use super::{ChunkReference, Metadata, failed};
use futures_lite::future::block_on;
use std::{
    io,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

/// Gets the answer to a read, on the thread that has it.
pub(super) type Done = Box<dyn FnOnce(io::Result<Arc<String>>) + Send>;

/// Answers with an error when the request is dropped unanswered: its reader
/// stopped or panicked.
struct Reply(Option<Done>);
impl Reply {
    fn send(mut self, result: io::Result<Arc<String>>) {
        if let Some(done) = self.0.take() {
            done(result);
        }
    }
}
impl Drop for Reply {
    fn drop(&mut self) {
        if let Some(done) = self.0.take() {
            done(Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "chunk reader stopped or panicked",
            )));
        }
    }
}

struct Request {
    #[cfg(test)]
    panic: bool,
    #[cfg(test)]
    answers: Arc<std::sync::RwLock<()>>,
    metadata: Metadata,
    id: i64,
    /// Until the request is answered or dropped with its reader.
    outstanding: OutstandingRead,
    reply: Reply,
}
struct Reader {
    /// Few requests are ever queued: whoever sends one waits for its answer, or
    /// is a frame, which starts a few at most.
    sender: Mutex<Option<mpsc::Sender<Request>>>,
    /// Requests that are still queued then are not read any more.
    closing: Arc<AtomicBool>,
    thread: Mutex<Option<JoinHandle<()>>>,
    io_path: Option<std::path::PathBuf>,
}
impl Reader {
    fn open(path: &Path, name: &str) -> io::Result<Arc<Self>> {
        let (sender, incoming) = mpsc::channel::<Request>();
        let (ready, opened) = mpsc::sync_channel(1);
        let path = path.to_owned();
        let closing = Arc::new(AtomicBool::new(false));
        let stop = closing.clone();
        let thread = thread::Builder::new().name(name.into()).spawn(move || {
            // Includes connection/stat refresh and every query. A panic disconnects
            // each request's private reply rather than crossing the service boundary.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                block_on(run(path, incoming, ready, &stop));
            }));
        })?;
        let mut reader = Self {
            sender: Mutex::new(Some(sender)),
            closing,
            thread: Mutex::new(Some(thread)),
            io_path: None,
        };
        reader.io_path = opened.recv().map_err(failed)??;
        Ok(Arc::new(reader))
    }
    fn physical_read_bytes(&self) -> Option<u64> {
        let path = self.io_path.as_ref()?;
        let counters = std::fs::read_to_string(path).ok()?;
        counters
            .lines()
            .find_map(|line| line.strip_prefix("read_bytes: ")?.trim().parse().ok())
    }
    fn start(&self, reference: &ChunkReference, waits: &DiskWaits, done: Done) {
        let reply = Reply(Some(done));
        let sender = self
            .sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let Some(sender) = sender else {
            reply.send(Err(closed("chunk reader is closed")));
            return;
        };
        // A request that is not taken answers as it is dropped.
        let _ = sender.send(Request {
            #[cfg(test)]
            panic: false,
            #[cfg(test)]
            answers: waits.answers.clone(),
            metadata: reference.metadata.clone(),
            id: reference.id,
            outstanding: waits.begin(),
            reply,
        });
    }
    fn close(&self) {
        self.closing.store(true, Ordering::Release);
        self.sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(thread) = self
            .thread
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            // The last user of the text can be the answer to a frame's read,
            // which runs on this very thread; that ends by itself then.
            && thread.thread().id() != thread::current().id()
        {
            let _ = thread.join();
        }
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        self.close();
    }
}
fn closed(cause: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, cause)
}
struct Readers {
    foreground: Arc<Reader>,
    background: Arc<Reader>,
}
/// An epoch can be closed for Windows replacement, then reopened against its backup.
pub(crate) struct ReadEpoch {
    pub(crate) id: u64,
    reads: std::sync::atomic::AtomicU64,
    readers: Mutex<Option<Readers>>,
    path: Mutex<Option<std::path::PathBuf>>,
    waits: DiskWaits,
}
impl std::fmt::Debug for ReadEpoch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadEpoch")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}
impl ReadEpoch {
    pub(super) fn waits(&self) -> &DiskWaits {
        &self.waits
    }
    /// Number of body-read requests; metadata reconstruction does not increment it.
    pub(crate) fn read_count(&self) -> u64 {
        self.reads.load(std::sync::atomic::Ordering::Relaxed)
    }
    /// Linux foreground reader I/O only. Profiling calls this outside the timed read;
    /// ordinary requests perform no counter sampling. Unsupported hosts return None.
    pub(crate) fn foreground_physical_read_bytes(&self) -> Option<u64> {
        let readers = self.readers.lock().ok()?;
        readers.as_ref()?.foreground.physical_read_bytes()
    }
    pub(super) fn open(path: &Path, id: u64) -> io::Result<Arc<Self>> {
        let epoch = Arc::new(Self {
            id,
            reads: std::sync::atomic::AtomicU64::new(0),
            readers: Mutex::new(None),
            path: Mutex::new(None),
            waits: DiskWaits::default(),
        });
        epoch.reopen(path)?;
        Ok(epoch)
    }
    pub(crate) fn empty(id: u64) -> Arc<Self> {
        Arc::new(Self {
            id,
            reads: std::sync::atomic::AtomicU64::new(0),
            readers: Mutex::new(None),
            path: Mutex::new(None),
            waits: DiskWaits::default(),
        })
    }
    pub(crate) fn ensure_open(&self) -> io::Result<()> {
        let closed = self
            .readers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_none();
        if closed && let Some(path) = self.path() {
            self.reopen(&path)?;
        }
        Ok(())
    }
    pub(crate) fn path(&self) -> Option<std::path::PathBuf> {
        self.path
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
    pub(crate) fn reopen(&self, path: &Path) -> io::Result<()> {
        let readers = Readers {
            foreground: Reader::open(path, "text-foreground")?,
            background: Reader::open(path, "text-background")?,
        };
        let previous = self
            .readers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .replace(readers);
        drop(previous);
        *self
            .path
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(path.to_owned());
        Ok(())
    }
    pub(crate) fn close(&self) {
        let readers = self
            .readers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(readers) = readers {
            readers.foreground.close();
            readers.background.close();
        }
    }
    /// Waits for as long as the disk takes: only an answer says whether the
    /// text can be read.
    pub(super) fn load(
        &self,
        reference: &ChunkReference,
        background: bool,
    ) -> io::Result<Arc<String>> {
        let (reply, result) = mpsc::sync_channel(1);
        let done = move |answer| drop(reply.send(answer));
        self.start_on(reference, background, Box::new(done));
        let gone = |_| closed("chunk reader stopped or panicked");
        match result.recv_timeout(SHOWN_AFTER) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.waits.announce();
                result.recv().map_err(gone)?
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(gone(mpsc::RecvError)),
        }
    }
    /// Has the foreground reader read and `done` take the answer.
    pub(super) fn start(&self, reference: &ChunkReference, done: Done) {
        self.start_on(reference, false, done);
    }
    fn start_on(&self, reference: &ChunkReference, background: bool, done: Done) {
        self.reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let reader = {
            let readers = self
                .readers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            readers.as_ref().map(|readers| {
                if background {
                    readers.background.clone()
                } else {
                    readers.foreground.clone()
                }
            })
        };
        match reader {
            Some(reader) => reader.start(reference, &self.waits, done),
            None => done(Err(closed("chunk epoch is closed"))),
        }
    }
}
async fn run(
    path: std::path::PathBuf,
    incoming: mpsc::Receiver<Request>,
    ready: mpsc::SyncSender<io::Result<Option<std::path::PathBuf>>>,
    closing: &AtomicBool,
) {
    let (_database, connection) = match open_database(&path).await {
        Ok(pair) => {
            let _ = ready.send(Ok(thread_io_path()));
            pair
        }
        Err(cause) => {
            let _ = ready.send(Err(cause));
            return;
        }
    };
    let mut statement = None;
    while let Ok(request) = incoming.recv() {
        #[cfg(test)]
        assert!(!request.panic, "injected chunk reader engine panic");
        #[cfg(test)]
        drop(request.answers.read());
        let result = loop {
            if closing.load(Ordering::Acquire) {
                break Err(closed("chunk reader is closed"));
            }
            match read(&connection, &mut statement, request.id, &request.metadata).await {
                Err(turso::Error::Busy(_)) => thread::sleep(Duration::from_millis(1)),
                result => break result.map_err(failed),
            }
        };
        // Whoever gets the answer finds the wait over.
        drop(request.outstanding);
        request.reply.send(result);
    }
}
async fn open_database(path: &Path) -> io::Result<(turso::Database, turso::Connection)> {
    let database = turso::Builder::new_local(
        path.to_str()
            .ok_or_else(|| failed("chunk store path is not UTF-8"))?,
    )
    .with_io(turso::IoBackend::Syscall)
    .build()
    .await
    .map_err(failed)?;
    let connection = database.connect().map_err(failed)?;
    connection
        .execute_batch("PRAGMA synchronous=FULL; PRAGMA cache_size=-512; PRAGMA foreign_keys=ON;")
        .await
        .map_err(failed)?;
    Ok((database, connection))
}
/// The reader thread's I/O counters, where the platform has them.
fn thread_io_path() -> Option<std::path::PathBuf> {
    if cfg!(target_os = "linux") {
        std::fs::read_link("/proc/thread-self")
            .ok()
            .map(|path| std::path::PathBuf::from("/proc").join(path).join("io"))
    } else {
        None
    }
}
async fn read(
    connection: &turso::Connection,
    cached: &mut Option<turso::Statement>,
    id: i64,
    metadata: &Metadata,
) -> Result<Arc<String>, turso::Error> {
    let statement = match cached {
        Some(statement) => statement,
        None => cached.insert(
            connection
                .prepare("SELECT body FROM chunk_bodies WHERE chunk_id=?")
                .await?,
        ),
    };
    let result = query_body(statement, id).await;
    // Failed queries can retain a cursor or Busy state. Recreate the VM on retry.
    if result.is_err() {
        *cached = None;
    }
    verified_text(result?, metadata).map(Arc::new)
}
/// The one stored body of chunk `id`.
async fn query_body(statement: &mut turso::Statement, id: i64) -> Result<Vec<u8>, turso::Error> {
    let mut rows = statement.query([id]).await?;
    let row = rows
        .next()
        .await?
        .ok_or_else(|| turso::Error::ConversionFailure("missing immutable text chunk".into()))?;
    let body = row.get::<Vec<u8>>(0)?;
    if rows.next().await?.is_some() {
        return Err(turso::Error::ConversionFailure(
            "duplicate immutable text chunk".into(),
        ));
    }
    Ok(body)
}
/// `body` as text, when its digest and every metric match `metadata`.
fn verified_text(body: Vec<u8>, metadata: &Metadata) -> Result<String, turso::Error> {
    if body.len() != metadata.byte_len || blake3::hash(&body).as_bytes() != &metadata.digest {
        return Err(turso::Error::ConversionFailure(
            "immutable text chunk length/digest mismatch".into(),
        ));
    }
    let text = String::from_utf8(body)
        .map_err(|cause| turso::Error::ConversionFailure(cause.to_string()))?;
    if text.chars().count() as u64 != metadata.char_len
        || memchr::memchr_iter(b'\n', text.as_bytes()).count() as u64 != metadata.newline_count
        || text.is_ascii() != metadata.is_ascii
        || text.ends_with('\n') != metadata.ends_with_lf
    {
        return Err(turso::Error::ConversionFailure(
            "immutable text metrics mismatch".into(),
        ));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    impl ReadEpoch {
        pub(crate) fn panic_foreground_for_test(&self) {
            let foreground = {
                let readers = self.readers.lock().unwrap();
                readers.as_ref().unwrap().foreground.clone()
            };
            let (reply, result) = mpsc::sync_channel(1);
            let sender = foreground.sender.lock().unwrap().clone().unwrap();
            sender
                .send(Request {
                    panic: true,
                    answers: Arc::default(),
                    id: 0,
                    metadata: Metadata::measure(""),
                    outstanding: self.waits.begin(),
                    reply: Reply(Some(Box::new(move |answer| drop(reply.send(answer))))),
                })
                .unwrap();
            let answer = result.recv_timeout(Duration::from_secs(2));
            assert!(answer.unwrap().is_err());
        }
    }

    /// The statement is prepared once and kept, and prepared again after a
    /// query that failed: that one may still hold a cursor.
    #[test]
    fn a_failed_query_drops_the_statement_and_the_next_read_prepares_it_again() {
        let root = tempfile::tempdir().unwrap();
        block_on(async {
            let path = root.path().join("chunks.db");
            let (_database, connection) = open_database(&path).await.unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE chunk_bodies(chunk_id INTEGER, body BLOB); \
                     INSERT INTO chunk_bodies VALUES(1,x'6f6e65'),(2,x'74776f'),(2,x'74776f');",
                )
                .await
                .unwrap();
            let one = Metadata::measure("one");
            let mut statement = None;
            assert_eq!(
                *read(&connection, &mut statement, 1, &one).await.unwrap(),
                "one"
            );
            assert!(statement.is_some());
            // A duplicate row fails with the cursor still open, a missing one
            // after it is done.
            for id in [2, 3] {
                let two = Metadata::measure("two");
                assert!(read(&connection, &mut statement, id, &two).await.is_err());
                assert!(statement.is_none(), "{id}");
                assert_eq!(
                    *read(&connection, &mut statement, 1, &one).await.unwrap(),
                    "one"
                );
                assert!(statement.is_some(), "{id}");
            }
        });
    }
}
