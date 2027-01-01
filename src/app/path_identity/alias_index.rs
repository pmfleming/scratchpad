//! Which of many paths name one file, for the length of one sweep over them.
//!
//! `FilePath::compare` decides that for two paths by looking at both,
//! so comparing every opened file with every open one takes a million looks
//! for a thousand files. The index looks at each path once and offers, for
//! another path, only those that led to the same place or the same file.
//! They are candidates: `compare` looks at both paths again and decides.
//!
//! What the index has seen ages, and only a hit is checked. When an open file
//! is replaced by one that has a second name, nothing leads from that name to
//! the open file until it is looked at again; the app's own saves replace
//! files this way. So an index is made, used and dropped inside one
//! synchronous sweep. It is never part of the tab manager or a session.
use super::observed::SeenFile;
use super::{FilePath, ObservedPath, Place};
use crate::app::platform::file_identity::FileId;
use std::collections::HashMap;
use std::path::PathBuf;

/// Paths looked at once each, with what the caller keeps for each.
pub(crate) struct AliasIndex<V> {
    entries: Vec<(FilePath, V)>,
    by_spelling: HashMap<FilePath, usize>,
    by_place: HashMap<PathBuf, Vec<usize>>,
    by_file: HashMap<FileId, Vec<usize>>,
    /// Paths the look failed for: offered for every other path.
    unknown: Vec<usize>,
}

impl<V> Default for AliasIndex<V> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            by_spelling: HashMap::new(),
            by_place: HashMap::new(),
            by_file: HashMap::new(),
            unknown: Vec::new(),
        }
    }
}

impl<V> AliasIndex<V> {
    /// The number of different spellings.
    pub(crate) fn len(&self) -> usize {
        self.by_spelling.len()
    }

    pub(crate) fn insert(&mut self, observed: ObservedPath, value: V) {
        let entry = self.entries.len();
        let ObservedPath { path, place, file } = observed;
        if let Place::Found(place) = place {
            self.by_place.entry(place).or_default().push(entry);
        }
        match file {
            SeenFile::Identified(id) => self.by_file.entry(id).or_default().push(entry),
            SeenFile::Unidentified => {}
            SeenFile::Unknown => self.unknown.push(entry),
        }
        self.by_spelling.insert(path.clone(), entry);
        self.entries.push((path, value));
    }

    /// What was kept for exactly this spelling.
    #[must_use]
    pub(crate) fn get(&self, path: &FilePath) -> Option<&V> {
        self.by_spelling
            .get(path)
            .map(|&entry| &self.entries[entry].1)
    }

    /// What was kept for this spelling, or for another one that is confirmed
    /// now to name the same file.
    #[must_use]
    pub(crate) fn find(&self, path: &ObservedPath) -> Option<&V> {
        self.get(path.path()).or_else(|| {
            self.candidates(path)
                .find(|(other, _)| other.is_same_file(path.path()))
                .map(|(_, value)| value)
        })
    }

    /// Entries that may name the file of `path`, none of them confirmed. All
    /// of them when the look at `path` failed.
    pub(crate) fn candidates<'a>(
        &'a self,
        path: &ObservedPath,
    ) -> impl Iterator<Item = &'a (FilePath, V)> + use<'a, V> {
        let listed = |entries: Option<&'a Vec<usize>>| entries.map_or(&[][..], Vec::as_slice);
        let place = match path.place() {
            Place::Found(place) => self.by_place.get(place),
            Place::Missing | Place::Unknown(_) => None,
        };
        // Every entry includes the unknown ones.
        let unknown = self.unknown.as_slice();
        let (file, unknown, all) = match path.file {
            SeenFile::Identified(id) => (self.by_file.get(&id), unknown, &[][..]),
            SeenFile::Unidentified => (None, unknown, &[][..]),
            SeenFile::Unknown => (None, &[][..], self.entries.as_slice()),
        };
        [listed(place), listed(file), unknown]
            .into_iter()
            .flatten()
            .map(|&entry| &self.entries[entry])
            .chain(all)
    }
}

#[cfg(test)]
mod tests;
