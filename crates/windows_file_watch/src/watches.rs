//! Which of the desired directories are watched, and what to report of them.
use crate::FileWatchEvent;
use notify::{Event, RecursiveMode, Watcher};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(crate) struct Watches<W> {
    watcher: W,
    desired: BTreeSet<PathBuf>,
    active: BTreeSet<PathBuf>,
    /// Directories that could not be watched, or no longer are. Their errors
    /// are not repeated, and they count as changed once they are watched.
    lost: BTreeSet<PathBuf>,
    changed: BTreeSet<PathBuf>,
    errors: BTreeMap<Option<PathBuf>, String>,
}

impl<W: Watcher> Watches<W> {
    pub(crate) fn new(watcher: W) -> Self {
        Self {
            watcher,
            desired: BTreeSet::new(),
            active: BTreeSet::new(),
            lost: BTreeSet::new(),
            changed: BTreeSet::new(),
            errors: BTreeMap::new(),
        }
    }

    /// Whether every desired directory is watched.
    pub(crate) fn is_complete(&self) -> bool {
        self.active.len() == self.desired.len()
    }

    pub(crate) fn want(&mut self, dirs: BTreeSet<PathBuf>) {
        for dir in self.active.difference(&dirs) {
            // It can be gone already, and with it its watch.
            let _ = self.watcher.unwatch(dir);
        }
        self.active.retain(|dir| dirs.contains(dir));
        self.lost.retain(|dir| dirs.contains(dir));
        self.desired = dirs;
    }

    /// Watches the desired directories that are not watched, where possible.
    pub(crate) fn watch_missing(&mut self) {
        let missing: Vec<_> = self.desired.difference(&self.active).cloned().collect();
        for dir in missing {
            match self.watcher.watch(&dir, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    if self.lost.remove(&dir) {
                        // What happened to it in the meantime is not known.
                        self.changed.insert(dir.clone());
                    }
                    self.active.insert(dir);
                }
                Err(error) => {
                    if self.lost.insert(dir.clone()) {
                        self.errors.insert(Some(dir), error.to_string());
                    }
                }
            }
        }
    }

    pub(crate) fn take_in(&mut self, event: notify::Result<Event>) {
        match event {
            Ok(event) if event.need_rescan() => self.changed.extend(self.active.iter().cloned()),
            Ok(event) => {
                for path in &event.paths {
                    self.take_in_path(path, event.kind.is_remove());
                }
            }
            // An error about a directory ends its watch.
            Err(error) => {
                if error.paths.is_empty() {
                    self.errors.insert(None, error.to_string());
                }
                for dir in &error.paths {
                    if self.lose(dir) {
                        self.errors.insert(Some(dir.clone()), error.to_string());
                    }
                }
            }
        }
    }

    /// `path` is an entry of a watched directory, or such a directory itself,
    /// or both.
    fn take_in_path(&mut self, path: &Path, removed: bool) {
        if let Some(dir) = path.parent().and_then(|parent| self.active.get(parent)) {
            self.changed.insert(dir.clone());
        }
        if removed {
            self.lose(path);
        } else if let Some(dir) = self.active.get(path) {
            self.changed.insert(dir.clone());
        }
    }

    /// Takes note that `dir` is not watched any more, if it was.
    fn lose(&mut self, dir: &Path) -> bool {
        let Some(dir) = self.active.take(dir) else {
            return false;
        };
        self.changed.insert(dir.clone());
        self.lost.insert(dir)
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
