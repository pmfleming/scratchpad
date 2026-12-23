//! Which of many paths name one file, for the length of one sweep over them.
//!
//! `CanonicalPathKey::matches` decides that for two paths by looking at both,
//! so comparing every opened file with every open one takes a million looks
//! for a thousand files. The index looks at each path once and offers, for
//! another path, only those that led to the same place or the same file.
//! They are candidates: `matches` looks at both paths again and decides.
//!
//! What the index has seen ages, and only a hit is checked. When an open file
//! is replaced by one that has a second name, nothing leads from that name to
//! the open file until it is looked at again; the app's own saves replace
//! files this way. So an index is made, used and dropped inside one
//! synchronous sweep. It is never part of the tab manager or a session.
use super::{CanonicalPathKey, Path, PathBuf, PathResolution, io};
use crate::app::platform::file_identity::{FileId, file_id};
use std::collections::HashMap;

/// What one look at the end of a path found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeenFile {
    Identified(FileId),
    /// No file is there, or its filesystem has no identifiers. Such a path
    /// matches another only by leading to the same place.
    Unidentified,
    /// The look failed, which says nothing about the file.
    Unknown,
}

/// A path as it was just now: where it leads and which file is there.
#[derive(Clone, Debug)]
pub(crate) struct ObservedPath {
    key: CanonicalPathKey,
    file: SeenFile,
}

impl ObservedPath {
    #[must_use]
    pub(crate) fn new(path: &Path) -> Self {
        Self::look(CanonicalPathKey::from_path(path))
    }

    /// Looks at the path of an older key now; nothing the key found is reused.
    #[must_use]
    pub(crate) fn again(key: &CanonicalPathKey) -> Self {
        Self::look(CanonicalPathKey::resolve(key.requested.clone()))
    }

    /// This observation if it is of the path `key` asks for, or else a new one.
    #[must_use]
    pub(crate) fn or_again(&self, key: &CanonicalPathKey) -> Self {
        if self.key == *key {
            self.clone()
        } else {
            Self::again(key)
        }
    }

    fn look(key: CanonicalPathKey) -> Self {
        #[cfg(test)]
        super::probe_counts::note(|counts| &mut counts.observed);
        let file = match file_id(&key.requested) {
            Ok(id) => SeenFile::Identified(id),
            Err(error) if tells_there_is_none(error.kind(), key.resolution) => {
                SeenFile::Unidentified
            }
            Err(_) => SeenFile::Unknown,
        };
        Self { key, file }
    }

    #[must_use]
    pub(crate) fn key(&self) -> &CanonicalPathKey {
        &self.key
    }

    /// Nothing is there, so no other spelling can match this path.
    #[must_use]
    pub(crate) fn is_missing(&self) -> bool {
        self.file == SeenFile::Unidentified && self.place().is_none()
    }

    fn place(&self) -> Option<&Path> {
        (self.key.resolution == PathResolution::Resolved).then_some(&self.key.comparison)
    }
}

/// Whether failing to read an identifier with `kind`, after this resolution of
/// the path, is itself an answer: there is no file, or none with an identifier.
fn tells_there_is_none(kind: io::ErrorKind, resolution: PathResolution) -> bool {
    let missing = |kind| matches!(kind, io::ErrorKind::NotFound | io::ErrorKind::NotADirectory);
    match resolution {
        PathResolution::Resolved => missing(kind) || kind == io::ErrorKind::Unsupported,
        PathResolution::Unresolved(unresolved) => missing(kind) && missing(unresolved),
        PathResolution::Unanchored(_) => false,
    }
}

/// Paths looked at once each, with what the caller keeps for each.
pub(crate) struct AliasIndex<V> {
    entries: Vec<(CanonicalPathKey, V)>,
    by_request: HashMap<CanonicalPathKey, usize>,
    by_place: HashMap<PathBuf, Vec<usize>>,
    by_file: HashMap<FileId, Vec<usize>>,
    /// Paths the look failed for: offered for every other path.
    unknown: Vec<usize>,
}

impl<V> Default for AliasIndex<V> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            by_request: HashMap::new(),
            by_place: HashMap::new(),
            by_file: HashMap::new(),
            unknown: Vec::new(),
        }
    }
}

impl<V> AliasIndex<V> {
    /// The number of different spellings.
    pub(crate) fn len(&self) -> usize {
        self.by_request.len()
    }

    pub(crate) fn insert(&mut self, path: ObservedPath, value: V) {
        let entry = self.entries.len();
        if let Some(place) = path.place() {
            self.by_place
                .entry(place.to_owned())
                .or_default()
                .push(entry);
        }
        match path.file {
            SeenFile::Identified(id) => self.by_file.entry(id).or_default().push(entry),
            SeenFile::Unidentified => {}
            SeenFile::Unknown => self.unknown.push(entry),
        }
        self.by_request.insert(path.key.clone(), entry);
        self.entries.push((path.key, value));
    }

    /// What was kept for exactly this spelling.
    #[must_use]
    pub(crate) fn get(&self, key: &CanonicalPathKey) -> Option<&V> {
        self.by_request
            .get(key)
            .map(|&entry| &self.entries[entry].1)
    }

    /// What was kept for this spelling, or for another one that is confirmed
    /// now to name the same file.
    #[must_use]
    pub(crate) fn find(&self, path: &ObservedPath) -> Option<&V> {
        self.get(&path.key).or_else(|| {
            self.candidates(path)
                .find(|(key, _)| key.matches(&path.key))
                .map(|(_, value)| value)
        })
    }

    /// Entries that may name the file of `path`, none of them confirmed. All
    /// of them when the look at `path` failed.
    pub(crate) fn candidates<'a>(
        &'a self,
        path: &ObservedPath,
    ) -> impl Iterator<Item = &'a (CanonicalPathKey, V)> + use<'a, V> {
        let listed = |entries: Option<&'a Vec<usize>>| entries.map_or(&[][..], Vec::as_slice);
        let place = path.place().and_then(|place| self.by_place.get(place));
        let (file, all) = match path.file {
            SeenFile::Identified(id) => (self.by_file.get(&id), &[][..]),
            SeenFile::Unidentified => (None, &[][..]),
            SeenFile::Unknown => (None, self.entries.as_slice()),
        };
        [listed(place), listed(file), &self.unknown]
            .into_iter()
            .flatten()
            .map(|&entry| &self.entries[entry])
            .chain(all)
    }
}

#[cfg(test)]
mod tests;
