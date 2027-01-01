//! Asynchronous, nonrecursive directory invalidation hints on Windows.
//!
//! Notifications tell the caller to recheck disk state; they are not a complete
//! file-operation log and do not contain file contents. The `notify` crate
//! makes the system calls. A worker thread keeps the watches: it tries again
//! for a directory that is missing, and watches one anew that was replaced.
#![forbid(unsafe_code)]

mod directory_id;
mod watches;

use std::collections::BTreeSet;
use std::fmt::Display;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::Instant;
use watches::Watches;

/// A disk-state invalidation hint or a watcher failure.
#[derive(Clone, Debug)]
pub enum FileWatchEvent {
    /// Recheck files in this watched directory, not just a particular filename.
    ///
    /// Events may be repeated or coalesced. A directory is also reported when
    /// the system lost the details of what changed in it.
    DirectoryChanged(
        /// The directory, spelled as it was given.
        PathBuf,
    ),
    /// A directory cannot be watched, or the worker could not start.
    WatchError {
        /// The directory, which is tried again and reported only once until it
        /// can be watched; `None` when nothing can be.
        path: Option<PathBuf>,
        /// A human-readable error, not a stable machine-readable error code.
        message: String,
    },
}

enum Message {
    SetDirectories(BTreeSet<PathBuf>),
    Notified(notify::Result<notify::Event>),
    Stop,
}

/// Owns a background worker that watches the desired directories.
///
/// Updates and notifications are asynchronous: an empty event queue does not
/// say that a directory is watched already, or unchanged. Dropping the service
/// asks the worker to stop without waiting for it.
pub struct FileWatchService {
    messages: Sender<Message>,
    events: Receiver<FileWatchEvent>,
    watched: BTreeSet<PathBuf>,
}

impl FileWatchService {
    /// Starts a watcher of no directories. Failing to start is delivered as a
    /// [`FileWatchEvent::WatchError`] without a path.
    ///
    /// `wake` is called on the worker thread each time events were queued.
    #[must_use]
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        let (messages, incoming) = mpsc::channel();
        let (event_tx, events) = mpsc::channel();
        let notified = messages.clone();
        let startup_errors = event_tx.clone();
        let spawned = std::thread::Builder::new()
            .name("scratchpad-file-watch".to_owned())
            .spawn(move || {
                if let Err(error) = watch_loop(&incoming, notified, &event_tx, &wake) {
                    report_error(&event_tx, None, error);
                    wake();
                }
            });
        if let Err(error) = spawned {
            report_error(&startup_errors, None, error);
        }
        Self {
            messages,
            events,
            watched: BTreeSet::new(),
        }
    }

    /// Replaces, rather than adds to, the directories to watch. Changes of a
    /// removed directory that are queued already may still be drained.
    pub fn set_watched_directories(&mut self, dirs: BTreeSet<PathBuf>) {
        if self.watched != dirs {
            let _ = self.messages.send(Message::SetDirectories(dirs.clone()));
            self.watched = dirs;
        }
    }

    /// Removes and returns the queued events without waiting for more.
    pub fn drain_events(&mut self) -> Vec<FileWatchEvent> {
        self.events.try_iter().collect()
    }
}

impl Drop for FileWatchService {
    fn drop(&mut self) {
        let _ = self.messages.send(Message::Stop);
    }
}

fn watch_loop(
    incoming: &Receiver<Message>,
    notified: Sender<Message>,
    events: &Sender<FileWatchEvent>,
    wake: &impl Fn(),
) -> notify::Result<()> {
    let watcher = notify::recommended_watcher(move |event| {
        let _ = notified.send(Message::Notified(event));
    })?;
    let mut watches = Watches::new(watcher, Instant::now());
    loop {
        let first = match next_message(incoming, watches.next_due(Instant::now())) {
            Ok(message) => Some(message),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        // What has arrived together is reported together, each directory once.
        for message in first.into_iter().chain(incoming.try_iter()) {
            match message {
                Message::SetDirectories(dirs) => watches.want(dirs),
                Message::Notified(event) => watches.take_in(event),
                Message::Stop => return Ok(()),
            }
        }
        watches.attend(Instant::now());
        if queue(watches.take_events(), events) {
            wake();
        }
    }
}

/// The next message, waited for until `due` at most.
fn next_message(
    incoming: &Receiver<Message>,
    due: Option<Instant>,
) -> Result<Message, RecvTimeoutError> {
    match due {
        Some(due) => incoming.recv_timeout(due.saturating_duration_since(Instant::now())),
        None => incoming.recv().map_err(|_| RecvTimeoutError::Disconnected),
    }
}

/// Whether there was anything to queue, for a caller that still listens.
fn queue(news: impl Iterator<Item = FileWatchEvent>, events: &Sender<FileWatchEvent>) -> bool {
    news.filter_map(|event| events.send(event).ok()).count() > 0
}

fn report_error(events: &Sender<FileWatchEvent>, path: Option<PathBuf>, error: impl Display) {
    let _ = events.send(FileWatchEvent::WatchError {
        path,
        message: error.to_string(),
    });
}

#[cfg(test)]
mod tests;
