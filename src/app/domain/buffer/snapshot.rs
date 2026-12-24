use super::{BufferLength, PieceTreeLite, display_line_count_from_piece_tree};
use crate::app::capacity_metrics;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::{Arc, Weak};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentChunk {
    pub core_range: Range<usize>,
    pub window_range: Range<usize>,
}

/// A revision number alone is not an identity: replacing a document resets it.
/// A shared logical revision survives anchor-only COW; edits and divergent clones
/// get a fresh identity. Weak ownership prevents address reuse without retaining text.
#[derive(Clone, Debug)]
pub(crate) struct SnapshotRevision {
    tree: Weak<()>,
    generation: u64,
}
impl SnapshotRevision {
    pub(super) fn new(tree: &Arc<PieceTreeLite>) -> Self {
        Self {
            tree: tree.snapshot_identity(),
            generation: tree.generation(),
        }
    }
}
impl PartialEq for SnapshotRevision {
    fn eq(&self, other: &Self) -> bool {
        self.generation == other.generation && self.tree.ptr_eq(&other.tree)
    }
}
impl Eq for SnapshotRevision {}

#[derive(Clone)]
pub struct DocumentSnapshot {
    length: BufferLength,
    revision: u64,
    source_revision: SnapshotRevision,
    piece_tree: Arc<PieceTreeLite>,
}

impl DocumentSnapshot {
    pub(crate) fn from_shared(piece_tree: Arc<PieceTreeLite>) -> Self {
        // The copy keeps the revision: it is the same text.
        Self::sharing(if piece_tree.has_live_anchors() {
            Arc::new(piece_tree.clone_without_anchors())
        } else {
            piece_tree
        })
    }

    pub(super) fn sharing(piece_tree: Arc<PieceTreeLite>) -> Self {
        let source_revision = SnapshotRevision::new(&piece_tree);
        let revision = piece_tree.generation();
        let length = BufferLength::from_metrics(
            piece_tree.metrics(),
            display_line_count_from_piece_tree(piece_tree.as_ref()),
        );
        Self {
            length,
            revision,
            source_revision,
            piece_tree,
        }
    }

    pub(crate) fn revision_key(&self) -> SnapshotRevision {
        self.source_revision.clone()
    }

    pub(crate) fn document_length(&self) -> BufferLength {
        self.length
    }

    #[must_use]
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    #[must_use]
    pub(crate) fn piece_tree(&self) -> &PieceTreeLite {
        self.piece_tree.as_ref()
    }

    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.length.chars
    }

    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.length.bytes
    }

    pub(crate) fn try_content_digest(&self) -> std::io::Result<String> {
        // It is wanted to the end, so there always is one.
        let digest = self.try_content_digest_while(|| true)?;
        Ok(digest.unwrap_or_default())
    }

    /// The digest, or nothing once `wanted` says no before one of the spans.
    pub(crate) fn try_content_digest_while(
        &self,
        wanted: impl Fn() -> bool,
    ) -> std::io::Result<Option<String>> {
        let mut hash = blake3::Hasher::new();
        for span in self.piece_tree.try_spans_for_range(0..self.len_chars()) {
            if !wanted() {
                return Ok(None);
            }
            hash.update(span?.text.as_bytes());
        }
        Ok(Some(hash.finalize().to_hex().to_string()))
    }

    #[must_use]
    pub fn line_count(&self) -> usize {
        self.length.lines
    }

    #[must_use]
    pub(crate) fn normalize_char_range(&self, range_chars: Range<usize>) -> Range<usize> {
        self.piece_tree.normalize_char_range(range_chars)
    }

    #[must_use]
    pub(crate) fn flatten_text(&self) -> String {
        let text = self.piece_tree.extract_text();
        capacity_metrics::record_full_text_flatten(text.len());
        text
    }

    #[must_use]
    pub(crate) fn flatten_range(&self, range_chars: Range<usize>) -> String {
        let text = self.piece_tree.extract_range(range_chars);
        capacity_metrics::record_range_flatten(text.len());
        text
    }

    #[must_use]
    pub(crate) fn extract_text(&self) -> String {
        self.flatten_text()
    }

    #[must_use]
    pub fn extract_range_bounded(
        &self,
        range_chars: Range<usize>,
        max_chars: usize,
    ) -> (String, bool) {
        self.piece_tree
            .extract_range_bounded(range_chars, max_chars)
    }

    /// Plan line-aligned windows on demand so a bounded scan can reuse the
    /// bodies read while locating each boundary, instead of pre-reading a file.
    #[must_use]
    pub fn chunk_iter_for_range(
        &self,
        range_chars: Range<usize>,
        target_chunk_chars: usize,
        leading_context_chars: usize,
        trailing_context_chars: usize,
    ) -> DocumentChunks<'_> {
        let range = self.normalize_char_range(range_chars);
        DocumentChunks {
            snapshot: self,
            next: range.start,
            range,
            chunk_chars: target_chunk_chars.max(1),
            leading: leading_context_chars,
            trailing: trailing_context_chars,
            boundaries: VecDeque::new(),
        }
    }

    #[must_use]
    pub fn search_text_cow(&self, range_chars: Option<Range<usize>>) -> (Cow<'_, str>, usize) {
        let normalized = range_chars.map_or_else(
            || self.full_char_range(),
            |range_chars| self.normalize_char_range(range_chars),
        );
        let start = normalized.start;
        (self.borrow_or_flatten_range(normalized), start)
    }

    /// A bounded search window on the background reader, without changing the
    /// viewport cache. The returned shared/owned text is its own read pin.
    pub(crate) fn try_search_text(
        &self,
        range: Option<Range<usize>>,
    ) -> std::io::Result<(super::piece_tree::PieceTreeText<'_>, usize)> {
        let range = range.map_or(0..self.len_chars(), |range| {
            self.normalize_char_range(range)
        });
        let offset = range.start;
        let mut spans = self.piece_tree.try_spans_for_range(range.clone());
        let Some(first) = spans.next().transpose()? else {
            return Ok((
                super::piece_tree::PieceTreeText::owned(String::new()),
                offset,
            ));
        };
        if first.char_len == range.len() {
            return Ok((first.text, offset));
        }
        let mut text = first.text.to_string();
        for span in spans {
            text.push_str(&span?.text);
        }
        Ok((super::piece_tree::PieceTreeText::owned(text), offset))
    }

    fn full_char_range(&self) -> Range<usize> {
        0..self.document_length().chars
    }

    fn borrow_or_flatten_range(&self, range_chars: Range<usize>) -> Cow<'_, str> {
        self.piece_tree
            .borrow_range(range_chars.clone())
            .map_or_else(
                || Cow::Owned(self.flatten_range(range_chars)),
                |text| text.into_cow(),
            )
    }
}

/// Windows planned before their text is searched, at most (`next_chunk_batch`),
/// and the one before them, whose boundary the first of them starts at.
const HELD_BOUNDARIES: usize = 9;

/// Lazy, line-aligned search windows. Constructing an iterator performs no body I/O.
/// Text that cannot be read while finding a boundary ends them with the error.
pub struct DocumentChunks<'a> {
    snapshot: &'a DocumentSnapshot,
    range: Range<usize>,
    next: usize,
    chunk_chars: usize,
    leading: usize,
    trailing: usize,
    /// The text read to find the last boundaries, still to be searched: held
    /// here so that no cache has to keep it from being read again.
    boundaries: VecDeque<super::piece_tree::PieceTreeText<'a>>,
}

impl DocumentChunks<'_> {
    /// The first line start after `rough_end`, or the end of the range.
    fn line_boundary_after(&mut self, rough_end: usize) -> std::io::Result<usize> {
        if rough_end >= self.range.end {
            return Ok(self.range.end);
        }
        let tree = &self.snapshot.piece_tree;
        let (boundary, text) = tree.try_next_line_start(rough_end, self.range.end)?;
        if self.boundaries.len() == HELD_BOUNDARIES {
            self.boundaries.pop_front();
        }
        self.boundaries.extend(text);
        Ok(boundary)
    }
}

impl Iterator for DocumentChunks<'_> {
    type Item = std::io::Result<DocumentChunk>;
    fn next(&mut self) -> Option<Self::Item> {
        let start = self.next;
        if start >= self.range.end {
            return None;
        }
        let rough_end = start.saturating_add(self.chunk_chars).min(self.range.end);
        let end = match self.line_boundary_after(rough_end) {
            Ok(boundary) => boundary,
            Err(error) => {
                self.next = self.range.end;
                return Some(Err(error));
            }
        };
        self.next = end;
        Some(Ok(DocumentChunk {
            core_range: start..end,
            window_range: self.range.start.max(start.saturating_sub(self.leading))
                ..self.range.end.min(end.saturating_add(self.trailing)),
        }))
    }
}

#[cfg(test)]
mod chunk_iterator_tests {
    #[test]
    fn store_backed_window_planning_is_lazy_and_preserves_line_boundaries() {
        use crate::app::services::{file_service::FileService, session_store::SessionStore};
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("source");
        let text = "alpha café 東京\n".repeat(1_000_000);
        std::fs::write(&path, &text).unwrap();
        let session = SessionStore::new(root.path().join("session"));
        let store = session.chunk_store_handle().unwrap();
        let document = FileService::read_file_in_store(&path, store.clone())
            .unwrap()
            .document;
        session.flush_text_chunks().unwrap();
        store.set_limits(0, 0);
        store.set_limits(16 * 1024 * 1024, 4 * 1024 * 1024);
        let snapshot = document.snapshot();
        let before = store.epoch().read_count();
        let mut windows = snapshot.chunk_iter_for_range(0..snapshot.len_chars(), 256 * 1024, 5, 5);
        assert_eq!(store.epoch().read_count(), before);
        let first = windows.next().unwrap().unwrap();
        assert_eq!(first.core_range.start, 0);
        assert!(
            store.epoch().read_count() - before < 8,
            "planning one window must not walk the full file"
        );
        let mut previous = first.core_range.end;
        for window in windows {
            let window = window.unwrap();
            assert_eq!(window.core_range.start, previous);
            assert!(window.window_range.start <= window.core_range.start);
            assert!(window.window_range.end >= window.core_range.end);
            previous = window.core_range.end;
            assert_eq!(
                snapshot.piece_tree().extract_range(previous - 1..previous),
                "\n"
            );
        }
        assert_eq!(previous, snapshot.len_chars());
    }

    /// A scan reads each stored chunk once and leaves the viewport's cache
    /// alone, even with no scan cache to keep what planning a window read.
    #[test]
    fn a_scan_reads_every_chunk_once_outside_the_foreground_cache() {
        use crate::app::services::{file_service::FileService, session_store::SessionStore};
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("source");
        std::fs::write(&path, "alpha café 東京\n".repeat(1_000_000)).unwrap();
        let session = SessionStore::new(root.path().join("session"));
        let store = session.chunk_store_handle().unwrap();
        let document = FileService::read_file_in_store(&path, store.clone())
            .unwrap()
            .document;
        session.flush_text_chunks().unwrap();
        store.set_limits(0, 0);
        store.set_scan_limits(0, 0);
        store.set_limits(16 * 1024 * 1024, 4 * 1024 * 1024);
        let snapshot = document.snapshot();
        let chunks = snapshot.piece_tree().metrics().pieces as u64;
        assert!(chunks > 20);
        let before = store.epoch().read_count();
        let mut windows = snapshot.chunk_iter_for_range(0..snapshot.len_chars(), 256 * 1024, 5, 5);
        loop {
            // Eight windows are planned before the first is read, as in a search.
            let batch: Vec<_> = windows.by_ref().take(8).map(Result::unwrap).collect();
            if batch.is_empty() {
                break;
            }
            for window in batch {
                snapshot.try_search_text(Some(window.window_range)).unwrap();
            }
        }
        let reads = store.epoch().read_count() - before;
        assert_eq!(reads, chunks);
        assert_eq!(store.cached_bytes(), 0);
    }

    #[test]
    fn window_boundaries_are_the_line_starts_the_tree_reports() {
        use crate::app::domain::buffer::PieceTreeLite;
        let mut tree = PieceTreeLite::from_string("é one\n\ntwo 東京\r\n".repeat(40));
        // Pieces with and without line breaks, cut inside lines.
        for (at, text) in [
            (3, "long 界 run"),
            (90, "\n"),
            (91, "x"),
            (200, "tail\nλ"),
            (0, "\n"),
        ] {
            tree.insert_with_source(at, text, crate::app::domain::PieceSource::Edit);
        }
        let end = tree.len_chars();
        for offset in 0..end {
            let line = tree.line_index_at_offset(offset) + 1;
            let expected = if line > tree.metrics().newlines {
                end
            } else {
                tree.line_info(line).start_char
            };
            for limit in [end, end.min(offset + 4)] {
                let (start, _) = tree.try_next_line_start(offset, limit).unwrap();
                assert_eq!(start, expected.min(limit), "from {offset}, at most {limit}");
            }
        }
    }
}
