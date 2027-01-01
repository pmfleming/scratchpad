//! Which of the desired directories are watched, and what to report of them.
use crate::{FileWatchEvent, directory_id::DirectoryId};
use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind, RecursiveMode, WatchPathConfig, Watcher};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long to wait before trying again to watch what could not be.
pub(crate) const RETRY: Duration = Duration::from_millis(250);
/// And how many times as long as the last try took: one that waits for a server
/// that does not answer holds up the news of every other directory.
const REST: u32 = 10;
/// How often to look whether a watched directory is still the one of its path:
/// the watch of one that was moved away goes with it, and nothing says so.
#[cfg(not(test))]
pub(crate) const LOOK: Duration = Duration::from_secs(5);
#[cfg(test)]
pub(crate) const LOOK: Duration = Duration::from_millis(500);

/// A directory that is watched.
struct Watch {
    /// What the watcher marks its events with: the number of no other watch.
    number: u64,
    /// Which directory it was, if its filesystem can tell.
    id: Option<DirectoryId>,
    since: Instant,
}

pub(crate) struct Watches<W> {
    watcher: W,
    desired: BTreeSet<PathBuf>,
    active: BTreeMap<PathBuf, Watch>,
    /// Directories that could not be watched, or no longer are. They count as
    /// changed once they are watched.
    lost: BTreeSet<PathBuf>,
    /// Directories whose errors were reported and that have not been watched
    /// for long since: further errors are not.
    reported: BTreeSet<PathBuf>,
    changed: BTreeSet<PathBuf>,
    errors: BTreeMap<Option<PathBuf>, String>,
    /// When to try the directories that are not watched; at once if `None`.
    retry_at: Option<Instant>,
    look_at: Instant,
    /// How many watches were begun.
    begun: u64,
}

impl<W: Watcher> Watches<W> {
    pub(crate) fn new(watcher: W, now: Instant) -> Self {
        Self {
            watcher,
            desired: BTreeSet::new(),
            active: BTreeMap::new(),
            lost: BTreeSet::new(),
            reported: BTreeSet::new(),
            changed: BTreeSet::new(),
            errors: BTreeMap::new(),
            retry_at: None,
            look_at: now + LOOK,
            begun: 0,
        }
    }

    pub(crate) fn want(&mut self, dirs: BTreeSet<PathBuf>) {
        for (dir, _) in self.active.extract_if(.., |dir, _| !dirs.contains(dir)) {
            // It can be gone already, and with it its watch.
            let _ = self.watcher.unwatch(&dir);
        }
        self.lost.retain(|dir| dirs.contains(dir));
        self.reported.retain(|dir| dirs.contains(dir));
        self.desired = dirs;
        self.retry_at = None;
    }

    /// Whether every desired directory is watched.
    fn is_complete(&self) -> bool {
        self.active.len() == self.desired.len()
    }

    /// When `attend` has something to do even if nothing is notified.
    pub(crate) fn next_due(&self, now: Instant) -> Option<Instant> {
        let retry = (!self.is_complete()).then(|| self.retry_at.unwrap_or(now));
        let look = (!self.active.is_empty()).then_some(self.look_at);
        retry.into_iter().chain(look).min()
    }

    /// Looks after the watches, as far as it is time to.
    pub(crate) fn attend(&mut self, now: Instant) {
        if self.look_at <= now {
            self.look_at = now + LOOK;
            self.look(now);
        }
        if !self.is_complete() && self.retry_at.is_none_or(|at| at <= now) {
            let started = Instant::now();
            self.watch_missing(now);
            let pause = started.elapsed() * (REST + 1);
            self.retry_at = Some(now + RETRY.max(pause));
        }
    }

    /// Gives up the watches of directories that are not at their path now.
    fn look(&mut self, now: Instant) {
        let mut moved = Vec::new();
        for (dir, watch) in &self.active {
            if watch.id.is_some_and(|id| !id.may_be_at(dir)) {
                moved.push(dir.clone());
            } else if now.duration_since(watch.since) >= LOOK {
                self.reported.remove(dir);
            }
        }
        for dir in moved {
            self.lose(&dir);
        }
    }

    fn watch_missing(&mut self, now: Instant) {
        let is_missing = |dir: &&PathBuf| !self.active.contains_key(*dir);
        let missing: Vec<_> = self.desired.iter().filter(is_missing).cloned().collect();
        for dir in missing {
            // Identified first: if it is replaced in between, the next look
            // finds another directory than this one.
            let id = DirectoryId::of(&dir);
            self.begun += 1;
            let number = self.begun;
            let config = WatchPathConfig::new(RecursiveMode::NonRecursive).with_user_data(number);
            match self.watcher.watch_with(&dir, config) {
                Ok(()) => {
                    if self.lost.remove(&dir) {
                        // What happened to it in the meantime is not known.
                        self.changed.insert(dir.clone());
                    }
                    let since = now;
                    self.active.insert(dir, Watch { number, id, since });
                }
                Err(error) => {
                    self.lost.insert(dir.clone());
                    self.report(dir, &error);
                }
            }
        }
    }

    pub(crate) fn take_in(&mut self, event: notify::Result<Event>) {
        match event {
            Ok(event) if event.need_rescan() => self.take_in_loss(event.user_data()),
            Ok(event) => {
                for path in &event.paths {
                    self.take_in_path(path, event.kind);
                }
            }
            Err(error) if error.paths.is_empty() => {
                self.errors.insert(None, error.to_string());
            }
            // An error about a directory ends its watch.
            Err(error) => {
                for dir in &error.paths {
                    if self.lose(dir) {
                        self.report(dir.clone(), &error);
                    }
                }
            }
        }
    }

    /// The details of some changes were lost, by the watch of this number if it
    /// is known. One given up since counts as changed already.
    fn take_in_loss(&mut self, number: Option<u64>) {
        let concerned = |watch: &Watch| number.is_none_or(|number| number == watch.number);
        let active = self.active.iter();
        let changed = active.filter(|(_, watch)| concerned(watch));
        self.changed.extend(changed.map(|(dir, _)| dir.clone()));
    }

    /// `path` is an entry of a watched directory, or such a directory itself,
    /// or both.
    fn take_in_path(&mut self, path: &Path, kind: EventKind) {
        if let Some(parent) = path.parent()
            && self.active.contains_key(parent)
        {
            self.changed.insert(parent.to_owned());
        }
        let moved_away = EventKind::Modify(ModifyKind::Name(RenameMode::From));
        if kind.is_remove() || kind == moved_away {
            self.lose(path);
        } else if self.active.contains_key(path) {
            self.changed.insert(path.to_owned());
        }
    }

    /// Gives up the watch of `dir`, if there is one, to begin a new one.
    fn lose(&mut self, dir: &Path) -> bool {
        let Some((dir, _)) = self.active.remove_entry(dir) else {
            return false;
        };
        // One that was moved is still watched where it is now.
        let _ = self.watcher.unwatch(&dir);
        self.changed.insert(dir.clone());
        self.lost.insert(dir);
        true
    }

    fn report(&mut self, dir: PathBuf, error: &notify::Error) {
        if self.reported.insert(dir.clone()) {
            self.errors.insert(Some(dir), error.to_string());
        }
    }

    /// What to report since the last call: each directory at most once.
    pub(crate) fn take_events(&mut self) -> impl Iterator<Item = FileWatchEvent> + use<W> {
        let errors = std::mem::take(&mut self.errors).into_iter();
        let changed = std::mem::take(&mut self.changed).into_iter();
        errors
            .map(|(path, message)| FileWatchEvent::WatchError { path, message })
            .chain(changed.map(FileWatchEvent::DirectoryChanged))
    }
}

#[cfg(test)]
mod tests;
