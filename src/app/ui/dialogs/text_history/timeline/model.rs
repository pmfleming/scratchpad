use crate::app::{
    app_state::ScratchpadApp,
    domain::BufferState,
    services::session_store::timeline::{TimelineCursor, TimelineId, TimelineKind, TimelineRow},
};
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
struct DocumentRows {
    /// The first and last entries' sequence numbers and the entry count.
    stamp: (u64, usize, u64),
    name: String,
    path: Option<String>,
    keys: HashMap<u64, TimelineCursor>,
}

/// Which of a document's entries need rows.
#[derive(Debug, PartialEq)]
enum Stale {
    All,
    From(usize),
}

impl DocumentRows {
    /// None when the cached rows match; a shorter history, a new first entry or a
    /// renamed document rebuilds them; otherwise indexing resumes at the last entry,
    /// which coalescing may have changed.
    fn stale(&self, stamp: (u64, usize, u64), name: &str, path: Option<&str>) -> Option<Stale> {
        let same_source =
            self.stamp.0 == stamp.0 && self.name == name && self.path.as_deref() == path;
        if same_source && self.stamp == stamp {
            None
        } else if same_source && stamp.1 >= self.stamp.1 {
            Some(Stale::From(self.stamp.1.saturating_sub(1)))
        } else {
            Some(Stale::All)
        }
    }

    /// Replaces the rows of `buffer`'s entries from `start` on; coalescing keeps a row's key.
    fn index(
        &mut self,
        rows: &mut BTreeMap<TimelineCursor, TimelineRow>,
        buffer: &BufferState,
        start: usize,
        path: Option<&String>,
    ) {
        let document = buffer.document();
        for entry in document
            .history_entries()
            .iter()
            .skip(start)
            .filter(|e| e.summary != "Initial contents")
        {
            let cursor = TimelineCursor {
                sequence: entry.global_seq,
                document: buffer.temp_id.clone(),
                node: entry.id,
            };
            if let Some(old) = self.keys.insert(entry.id, cursor.clone()) {
                rows.remove(&old);
            }
            let row = TimelineRow {
                cursor: cursor.clone(),
                timestamp: entry.edited_at,
                name: buffer.name.clone(),
                path: path.cloned(),
                summary: entry.summary.clone(),
                preview: entry.label_preview(document.piece_tree()),
                kind: TimelineKind::Edit(entry.source),
            };
            rows.insert(cursor, row);
        }
    }
}

/// Ordered metadata for hydrated documents. Coalescing updates one stable row;
/// navigation does not rebuild the index or touch any closed edit tree.
#[derive(Default)]
pub(super) struct LiveRows {
    pub(crate) rows: BTreeMap<TimelineCursor, TimelineRow>,
    pub(crate) retired: BTreeMap<TimelineCursor, TimelineRow>,
    documents: HashMap<String, DocumentRows>,
    search: String,
}

impl LiveRows {
    pub(crate) fn contains(&self, id: &TimelineId) -> bool {
        let TimelineId::Edit { document, node } = id else {
            return false;
        };
        self.documents
            .get(document)
            .is_some_and(|cache| cache.keys.contains_key(node))
    }

    pub(crate) fn update(&mut self, app: &ScratchpadApp, search: &str) -> (Vec<String>, bool) {
        let mut changed = false;
        if self.search != search {
            *self = Self {
                search: search.to_owned(),
                ..Self::default()
            };
            changed = true;
        }
        let mut loaded = Vec::new();
        for (index, tab) in app.tab_manager.tabs.as_slice().iter().enumerate() {
            if app.tab_manager.cold_session_tabs().contains_key(&index) {
                continue;
            }
            for buffer in tab.buffers().filter(|b| !b.is_loading_preview) {
                loaded.push(buffer.temp_id.clone());
                changed |= self.update_buffer(buffer, search);
            }
        }
        loaded.sort();
        loaded.dedup();
        changed |= self.retire_absent(&loaded);
        (loaded, changed)
    }

    fn update_buffer(&mut self, buffer: &BufferState, search: &str) -> bool {
        let entries = buffer.document().history_entries();
        let first = entries.first().map_or(0, |e| e.global_seq);
        let stamp = (
            first,
            entries.len(),
            entries.last().map_or(0, |e| e.global_seq),
        );
        // UTF-8 paths stay borrowed on the unchanged-frame path.
        let path = buffer.path.as_deref().map(std::path::Path::to_string_lossy);
        let stale = self
            .documents
            .get(&buffer.temp_id)
            .map_or(Some(Stale::All), |cache| {
                cache.stale(stamp, &buffer.name, path.as_deref())
            });
        let Some(stale) = stale else {
            return false;
        };
        let cache = self.documents.entry(buffer.temp_id.clone()).or_default();
        let start = match stale {
            Stale::All => {
                for (_, key) in cache.keys.drain() {
                    self.rows.remove(&key);
                }
                0
            }
            Stale::From(start) => start,
        };
        let path = path.map(std::borrow::Cow::into_owned);
        let matches = buffer.name.to_lowercase().contains(search)
            || path
                .as_ref()
                .is_some_and(|p| p.to_lowercase().contains(search));
        if matches {
            cache.index(&mut self.rows, buffer, start, path.as_ref());
        }
        cache.stamp = stamp;
        cache.name.clone_from(&buffer.name);
        cache.path = path;
        true
    }

    fn retire_absent(&mut self, loaded: &[String]) -> bool {
        // update_buffer has ensured that every loaded ID exists in documents.
        // Equal cardinality therefore means no document needs retiring.
        if loaded.len() == self.documents.len() {
            return false;
        }
        let mut changed = false;
        self.documents.retain(|id, cache| {
            if loaded.binary_search(id).is_ok() {
                return true;
            }
            for (_, key) in cache.keys.drain() {
                if let Some(row) = self.rows.remove(&key) {
                    self.retired.insert(key, row);
                }
            }
            changed = true;
            false
        });
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::{DocumentRows, Stale};

    #[test]
    fn cache_resumes_at_the_last_entry_and_rebuilds_on_rename_or_shorter_history() {
        let cache = DocumentRows {
            stamp: (1, 3, 9),
            name: "a.txt".into(),
            ..DocumentRows::default()
        };
        assert_eq!(cache.stale((1, 3, 9), "a.txt", None), None);
        assert_eq!(cache.stale((1, 3, 10), "a.txt", None), Some(Stale::From(2)));
        assert_eq!(cache.stale((1, 5, 12), "a.txt", None), Some(Stale::From(2)));
        assert_eq!(cache.stale((1, 2, 9), "a.txt", None), Some(Stale::All));
        assert_eq!(cache.stale((2, 3, 9), "a.txt", None), Some(Stale::All));
        assert_eq!(cache.stale((1, 3, 9), "b.txt", None), Some(Stale::All));
        assert_eq!(
            cache.stale((1, 3, 9), "a.txt", Some("/a.txt")),
            Some(Stale::All)
        );
    }
}
