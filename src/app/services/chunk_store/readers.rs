//! Dedicated bounded readers. A panic disconnects replies instead of unwinding a caller.
use super::{ChunkReference, Metadata, failed};
use futures_lite::future::block_on;
use std::{
    io,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

struct Request {
    #[cfg(test)]
    panic: bool,
    metadata: Metadata,
    id: i64,
    deadline: Instant,
    reply: mpsc::SyncSender<io::Result<Arc<String>>>,
}
struct Reader {
    sender: Mutex<Option<mpsc::SyncSender<Request>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    io_path: Option<std::path::PathBuf>,
}
impl Reader {
    fn open(path: &Path, name: &str) -> io::Result<Arc<Self>> {
        let (sender, incoming) = mpsc::sync_channel::<Request>(2);
        let (ready, opened) = mpsc::sync_channel(1);
        let path = path.to_owned();
        let thread = thread::Builder::new().name(name.into()).spawn(move || {
            // Includes connection/stat refresh and every query. A panic disconnects
            // each request's private reply rather than crossing the service boundary.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                block_on(run(path, incoming, ready));
            }));
        })?;
        let mut reader = Self {
            sender: Mutex::new(Some(sender)),
            thread: Mutex::new(Some(thread)),
            io_path: None,
        };
        reader.io_path = opened
            .recv_timeout(Duration::from_secs(10))
            .map_err(failed)??;
        Ok(Arc::new(reader))
    }
    fn physical_read_bytes(&self) -> Option<u64> {
        let path = self.io_path.as_ref()?;
        let counters = std::fs::read_to_string(path).ok()?;
        counters
            .lines()
            .find_map(|line| line.strip_prefix("read_bytes: ")?.trim().parse().ok())
    }
    fn load(&self, reference: &ChunkReference, background: bool) -> io::Result<Arc<String>> {
        let deadline = Instant::now()
            + if background {
                Duration::from_secs(5)
            } else {
                Duration::from_millis(250)
            };
        let sender = self
            .sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| io::Error::new(io::ErrorKind::BrokenPipe, "chunk reader is closed"))?;
        let (reply, result) = mpsc::sync_channel(1);
        let mut request = Request {
            #[cfg(test)]
            panic: false,
            metadata: reference.metadata.clone(),
            id: reference.id,
            deadline,
            reply,
        };
        loop {
            match sender.try_send(request) {
                Ok(()) => break,
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "chunk reader stopped or panicked",
                    ));
                }
                Err(mpsc::TrySendError::Full(queued)) => request = queued,
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "chunk reader queue deadline exceeded",
                ));
            }
            thread::sleep(Duration::from_millis(1));
        }
        result
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|cause| match cause {
                mpsc::RecvTimeoutError::Timeout => {
                    io::Error::new(io::ErrorKind::TimedOut, "chunk read deadline exceeded")
                }
                mpsc::RecvTimeoutError::Disconnected => io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "chunk reader stopped or panicked",
                ),
            })?
    }
    fn close(&self) {
        self.sender
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(thread) = self
            .thread
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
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
}
impl std::fmt::Debug for ReadEpoch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadEpoch")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}
impl ReadEpoch {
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
    pub(super) fn load(
        &self,
        reference: &ChunkReference,
        background: bool,
    ) -> io::Result<Arc<String>> {
        self.reads
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let reader = {
            let readers = self
                .readers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let readers = readers.as_ref().ok_or_else(|| {
                io::Error::new(io::ErrorKind::BrokenPipe, "chunk epoch is closed")
            })?;
            if background {
                readers.background.clone()
            } else {
                readers.foreground.clone()
            }
        };
        reader.load(reference, background)
    }
}
async fn run(
    path: std::path::PathBuf,
    incoming: mpsc::Receiver<Request>,
    ready: mpsc::SyncSender<io::Result<Option<std::path::PathBuf>>>,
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
        let result = loop {
            if Instant::now() >= request.deadline {
                break Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "chunk read deadline exceeded",
                ));
            }
            match read(&connection, &mut statement, request.id, &request.metadata).await {
                Err(turso::Error::Busy(_)) => thread::sleep(Duration::from_millis(1)),
                result => break result.map_err(failed),
            }
        };
        let _ = request.reply.send(result);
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
                    id: 0,
                    metadata: Metadata::measure(""),
                    deadline: Instant::now() + Duration::from_secs(1),
                    reply,
                })
                .unwrap();
            assert!(result.recv_timeout(Duration::from_secs(2)).is_err());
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
