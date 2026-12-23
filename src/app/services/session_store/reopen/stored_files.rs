//! Which stored document belongs to a file.
use crate::app::CanonicalPathKey;
use crate::app::path_identity::alias_index::{AliasIndex, ObservedPath};
use crate::app::path_identity::encoding;
use crate::app::services::session_store::database::StoredPath;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The stored paths, newest document first.
pub(in crate::app::services::session_store) struct StoredFiles {
    paths: Vec<StoredPath>,
    /// Where each path led when its document was last saved, which for most
    /// files is where it leads now.
    by_key: HashMap<String, Vec<usize>>,
    /// The newest document of each spelling, for files that are not there.
    by_spelling: HashMap<String, usize>,
    /// All files as they are now, looked at when a stored key does not answer.
    seen: OnceLock<AliasIndex<usize>>,
}

impl StoredFiles {
    pub(in crate::app::services::session_store) fn new(paths: Vec<StoredPath>) -> Self {
        let mut by_key: HashMap<_, Vec<_>> = HashMap::new();
        let mut by_spelling = HashMap::new();
        for (position, stored) in paths.iter().enumerate() {
            if let Some(key) = &stored.key {
                by_key.entry(key.clone()).or_default().push(position);
            }
            by_spelling.entry(stored.path.clone()).or_insert(position);
        }
        Self {
            paths,
            by_key,
            by_spelling,
            seen: OnceLock::new(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// The stored path that names the file of `path` now. One whose key is
    /// current is preferred, then the newest document.
    pub(in crate::app::services::session_store) fn find(
        &self,
        path: &ObservedPath,
    ) -> Option<&StoredPath> {
        let place = encoding::encode(path.key().as_path());
        let hinted = self.by_key.get(&place).into_iter().flatten().copied();
        if let Some(found) = self.first_match(hinted, path) {
            return Some(found);
        }
        if path.is_missing() {
            return self.by_spelling.get(&place).map(|&at| &self.paths[at]);
        }
        let seen = self.seen.get_or_init(|| self.look_at_all());
        let mut candidates: Vec<_> = seen.candidates(path).map(|(_, at)| *at).collect();
        candidates.extend(seen.get(path.key()));
        candidates.sort_unstable();
        self.first_match(candidates, path)
    }

    fn first_match(
        &self,
        positions: impl IntoIterator<Item = usize>,
        path: &ObservedPath,
    ) -> Option<&StoredPath> {
        let names_it = |stored: &&StoredPath| {
            encoding::decode(&stored.path)
                .is_ok_and(|stored| CanonicalPathKey::from_path(&stored).matches(path.key()))
        };
        positions
            .into_iter()
            .map(|at| &self.paths[at])
            .find(names_it)
    }

    fn look_at_all(&self) -> AliasIndex<usize> {
        let mut seen = AliasIndex::default();
        // The last entry of a spelling answers for it, so the newest goes last.
        for (position, stored) in self.paths.iter().enumerate().rev() {
            if let Ok(path) = encoding::decode(&stored.path) {
                seen.insert(ObservedPath::new(&path), position);
            }
        }
        seen
    }
}
