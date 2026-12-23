//! The files that were open when documents were asked for.
use crate::app::CanonicalPathKey;
use crate::app::path_identity::alias_index::{AliasIndex, ObservedPath};
use std::{borrow::Cow, path::Path, sync::OnceLock};

/// The files that were open when documents were asked for. Each is looked at
/// at most once, for all documents of a tab or of a batch. What was seen can
/// be old for the last ones; the tab manager looks again at every document
/// that arrives.
pub(super) struct ClaimedFiles<'a> {
    keys: Cow<'a, [CanonicalPathKey]>,
    seen: OnceLock<AliasIndex<()>>,
}

impl<'a> ClaimedFiles<'a> {
    pub(super) fn new(keys: impl Into<Cow<'a, [CanonicalPathKey]>>) -> Self {
        Self {
            keys: keys.into(),
            seen: OnceLock::new(),
        }
    }

    pub(super) fn has(&self, path: &Path) -> bool {
        if self.keys.is_empty() {
            return false;
        }
        let path = ObservedPath::new(path);
        if let Some(seen) = self.seen.get() {
            return seen.find(&path).is_some();
        }
        if self.keys.contains(path.key()) {
            return true;
        }
        let look_at_all = || {
            let mut seen = AliasIndex::default();
            for key in self.keys.iter() {
                seen.insert(ObservedPath::again(key), ());
            }
            seen
        };
        !path.is_missing() && self.seen.get_or_init(look_at_all).find(&path).is_some()
    }
}
