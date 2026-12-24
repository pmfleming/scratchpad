mod replay;
pub(crate) use replay::coalesce as coalesce_spans;
mod anchor;
#[cfg(test)]
mod byte_slice;
mod cursor;
mod edit;
mod metrics;
pub(super) mod preview;
pub(crate) mod query;
mod runtime;
mod shown;
mod slice;
pub use slice::PieceTreeSlice;
pub use storage::TextPin;
mod persistence;
mod storage;
pub(crate) use storage::{StorageBlock, StorageCapture};
mod support;
#[cfg(test)]
mod tests;
pub(crate) mod text_cache;

pub(crate) use super::history::{ByteSpan, PieceSource};
pub use anchor::{AnchorBias, AnchorId, AnchorOwner, AnchorOwnerKind};
pub use cursor::PieceTreeCharCursor;

use std::io;
use std::ops::{Deref, Range};
use std::path::Path;
use std::sync::Arc;

use anchor::{LeafAnchor, LeafId, PieceTreeAnchorState};
use metrics::{NodeMetricIndex, sum_node_metrics};
use runtime::PieceTreeRuntime;
use storage::PieceTreeStorage;
use support::{
    build_chunked_pieces, build_root_from_pieces, byte_index_for_char_offset,
    byte_range_for_char_range, line_lookup_in_leaves, measure_text, pack_pieces_into_leaves,
    recalculate_prefix_metrics,
};

const MAX_LEAF_BYTES: usize = 256 * 1024;
const MAX_LEAF_PIECES: usize = 16;
const MAX_LEAVES_PER_INTERNAL: usize = 16;
const MIN_LEAVES_PER_INTERNAL: usize = MAX_LEAVES_PER_INTERNAL / 4;
const PREVIEW_MAX_CHARS: usize = 96;

impl PieceTreeLite {
    pub(super) fn snapshot_identity(&self) -> std::sync::Weak<()> {
        self.runtime.revision()
    }

    /// Whether the tree is still the one `identity` (from
    /// [`Self::snapshot_identity`]) was taken of. O(1).
    pub(super) fn has_snapshot_identity(&self, identity: &std::sync::Weak<()>) -> bool {
        self.runtime.is_revision(identity)
    }
    pub(crate) fn intake_error(&self) -> Option<String> {
        self.storage.intake_error()
    }
    pub(crate) fn import_utf8_text(
        text: &str,
        context: &crate::app::services::chunk_store::ImportContext,
    ) -> io::Result<Self> {
        let (storage, pieces, _) = PieceTreeStorage::import_reader(
            text.as_bytes(),
            std::path::Path::new("decoded text"),
            context,
        )?;
        let mut tree = Self {
            storage,
            root: build_root_from_pieces(pieces),
            runtime: PieceTreeRuntime::default(),
            anchor_state: PieceTreeAnchorState::default(),
        };
        tree.assign_missing_leaf_ids();
        Ok(tree)
    }

    pub(crate) fn ram_tail_bytes(&self) -> usize {
        self.storage.ram_tail_bytes()
    }
    pub(crate) fn import_utf8_file(
        path: &Path,
        offset: u64,
        context: &crate::app::services::chunk_store::ImportContext,
    ) -> io::Result<(Self, super::StreamedTextInspection)> {
        let (storage, pieces, inspection) = PieceTreeStorage::import_utf8(path, offset, context)?;
        let mut tree = Self {
            storage,
            root: build_root_from_pieces(pieces),
            runtime: PieceTreeRuntime::default(),
            anchor_state: PieceTreeAnchorState::default(),
        };
        tree.assign_missing_leaf_ids();
        Ok((tree, inspection))
    }
    pub(crate) fn bind_store(
        &mut self,
        store: crate::app::services::chunk_store::ChunkStoreHandle,
    ) -> io::Result<()> {
        self.storage.bind_store(store)
    }
    pub(crate) fn store(&self) -> Option<&crate::app::services::chunk_store::ChunkStoreHandle> {
        self.storage.store()
    }
    pub(crate) fn set_bulk_intake(&mut self, enabled: bool) {
        self.storage.set_bulk_intake(enabled);
    }
}
const LINE_SAMPLE_STRIDE: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PieceTreeCharPosition {
    pub(crate) offset_chars: usize,
    pub(crate) line_index: usize,
    pub(crate) column_index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PieceTreeLineInfo {
    pub(crate) line_index: usize,
    pub start_char: usize,
    pub char_len: usize,
}

#[derive(Clone, Debug)]
pub struct PieceTreeText<'a> {
    storage: PieceTreeTextStorage<'a>,
}

#[derive(Clone, Debug)]
enum PieceTreeTextStorage<'a> {
    Borrowed(&'a str),
    Owned(String),
    Shared {
        text: Arc<String>,
        range: Range<usize>,
    },
}

impl<'a> PieceTreeText<'a> {
    pub(crate) fn borrowed(text: &'a str) -> Self {
        Self {
            storage: PieceTreeTextStorage::Borrowed(text),
        }
    }

    fn shared(text: Arc<String>, range: Range<usize>) -> Self {
        Self {
            storage: PieceTreeTextStorage::Shared { text, range },
        }
    }

    pub(crate) fn owned(text: String) -> Self {
        Self {
            storage: PieceTreeTextStorage::Owned(text),
        }
    }

    fn slice(self, range: Range<usize>) -> Self {
        match self.storage {
            PieceTreeTextStorage::Borrowed(text) => Self::borrowed(&text[range]),
            PieceTreeTextStorage::Owned(text) => Self::shared(Arc::new(text), range),
            PieceTreeTextStorage::Shared { text, range: base } => {
                Self::shared(text, base.start + range.start..base.start + range.end)
            }
        }
    }

    pub(crate) fn into_cow(self) -> std::borrow::Cow<'a, str> {
        match self.storage {
            PieceTreeTextStorage::Borrowed(text) => std::borrow::Cow::Borrowed(text),
            PieceTreeTextStorage::Owned(text) => std::borrow::Cow::Owned(text),
            PieceTreeTextStorage::Shared { text, range } => {
                std::borrow::Cow::Owned(text[range].to_owned())
            }
        }
    }
}

impl Deref for PieceTreeText<'_> {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        match &self.storage {
            PieceTreeTextStorage::Borrowed(text) => text,
            PieceTreeTextStorage::Owned(text) => text,
            PieceTreeTextStorage::Shared { text, range } => &text[range.clone()],
        }
    }
}

impl AsRef<str> for PieceTreeText<'_> {
    fn as_ref(&self) -> &str {
        self
    }
}

#[derive(Clone, Debug)]
pub struct PieceTreeSpan<'a> {
    pub text: PieceTreeText<'a>,
    pub(crate) char_start: usize,
    pub(crate) char_len: usize,
    #[cfg(test)]
    pub(crate) byte_span: ByteSpan,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PieceTreeMetrics {
    pub(crate) bytes: usize,
    pub(crate) chars: usize,
    pub newlines: usize,
    pub pieces: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PieceBuffer {
    Original,
    Add,
}

#[derive(Clone, Copy, Debug)]
struct Piece {
    buffer: PieceBuffer,
    start_byte: usize,
    byte_len: usize,
    char_len: usize,
    newline_count: usize,
    is_ascii: bool,
    ends_with_lf: bool,
}

#[derive(Clone, Copy, Debug)]
struct PieceLineSample {
    char_offset: u32,
    byte_offset: u32,
}

impl Piece {
    fn byte_span(&self) -> ByteSpan {
        ByteSpan {
            buffer: self.buffer,
            start_byte: self.start_byte as u64,
            byte_len: self.byte_len as u64,
            char_len: self.char_len as u64,
        }
    }

    fn from_slice(buffer: PieceBuffer, start_byte: usize, text: &str) -> Self {
        let metrics = measure_text(text);
        Self {
            buffer,
            start_byte,
            byte_len: metrics.byte_len,
            char_len: metrics.char_len,
            newline_count: metrics.newline_count,
            is_ascii: metrics.is_ascii,
            ends_with_lf: text.ends_with('\n'),
        }
    }

    fn metrics(&self) -> PieceTreeMetrics {
        PieceTreeMetrics {
            bytes: self.byte_len,
            chars: self.char_len,
            newlines: self.newline_count,
            pieces: 1,
        }
    }
}

fn build_line_samples(text: &str, is_ascii: bool) -> Arc<Vec<PieceLineSample>> {
    let samples = if is_ascii {
        memchr::memchr_iter(b'\n', text.as_bytes())
            .enumerate()
            .filter_map(|(index, byte_offset)| {
                (index % LINE_SAMPLE_STRIDE == LINE_SAMPLE_STRIDE - 1).then_some(PieceLineSample {
                    char_offset: byte_offset as u32,
                    byte_offset: byte_offset as u32,
                })
            })
            .collect::<Vec<_>>()
    } else {
        text.char_indices()
            .enumerate()
            .filter_map(|(char_offset, (byte_offset, ch))| {
                (ch == '\n').then_some((char_offset, byte_offset))
            })
            .enumerate()
            .filter_map(|(index, (char_offset, byte_offset))| {
                (index % LINE_SAMPLE_STRIDE == LINE_SAMPLE_STRIDE - 1).then_some(PieceLineSample {
                    char_offset: char_offset as u32,
                    byte_offset: byte_offset as u32,
                })
            })
            .collect::<Vec<_>>()
    };
    Arc::new(samples)
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PieceTreeLeaf {
    leaf_id: LeafId,
    pieces: Vec<Piece>,
    metrics: PieceTreeMetrics,
    piece_start_chars: Vec<usize>,
    piece_start_newlines: Vec<usize>,
    anchors: Vec<LeafAnchor>,
}

impl PieceTreeLeaf {
    fn push_piece_for_pack(&mut self, piece: Piece) {
        if piece.byte_len == 0 {
            return;
        }

        if let Some(last) = self.pieces.last_mut()
            && last.buffer == piece.buffer
            && last.start_byte + last.byte_len == piece.start_byte
        {
            last.byte_len += piece.byte_len;
            last.char_len += piece.char_len;
            last.newline_count += piece.newline_count;
            last.is_ascii &= piece.is_ascii;
            last.ends_with_lf = piece.ends_with_lf;
            self.metrics.bytes += piece.byte_len;
            self.metrics.chars += piece.char_len;
            self.metrics.newlines += piece.newline_count;
        } else {
            self.metrics.add_assign(piece.metrics());
            self.pieces.push(piece);
        }
    }

    fn recalculate(&mut self) {
        self.metrics = recalculate_prefix_metrics(
            &self.pieces,
            &mut self.piece_start_chars,
            &mut self.piece_start_newlines,
            Piece::metrics,
        );
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PieceTreeInternalNode {
    leaves: Vec<PieceTreeLeaf>,
    metrics: PieceTreeMetrics,
    leaf_start_chars: Vec<usize>,
    leaf_start_newlines: Vec<usize>,
    anchor_count: usize,
}

impl PieceTreeInternalNode {
    fn recalculate(&mut self) {
        if self.leaves.is_empty() {
            self.leaves.push(PieceTreeLeaf::default());
        }

        for leaf in &mut self.leaves {
            leaf.recalculate();
        }
        self.recalculate_from_leaf_metrics();
    }

    fn recalculate_from_leaf_metrics(&mut self) {
        self.metrics = recalculate_prefix_metrics(
            &self.leaves,
            &mut self.leaf_start_chars,
            &mut self.leaf_start_newlines,
            |leaf| leaf.metrics,
        );
        self.anchor_count = self.leaves.iter().map(|leaf| leaf.anchors.len()).sum();
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct PieceTreeRoot {
    nodes: Vec<PieceTreeInternalNode>,
    metrics: PieceTreeMetrics,
    node_metric_index: NodeMetricIndex,
    anchor_count: usize,
}

impl PieceTreeRoot {
    fn recalculate(&mut self) {
        if self.nodes.is_empty() {
            self.nodes.push(PieceTreeInternalNode::default());
        }

        for node in &mut self.nodes {
            node.recalculate();
        }
        self.recalculate_from_node_metrics();
    }

    fn recalculate_from_node_metrics(&mut self) {
        self.metrics = sum_node_metrics(&self.nodes);
        self.node_metric_index.rebuild(&self.nodes);
        self.anchor_count = self.nodes.iter().map(|node| node.anchor_count).sum();
    }

    fn replace_recalculated_nodes(
        &mut self,
        range: Range<usize>,
        replacement_nodes: Vec<PieceTreeInternalNode>,
    ) {
        let old_node_metrics = self.nodes[range.clone()]
            .iter()
            .map(|node| node.metrics)
            .collect::<Vec<_>>();
        let old_metrics = sum_node_metrics(&self.nodes[range.clone()]);
        let old_anchor_count = self.nodes[range.clone()]
            .iter()
            .map(|node| node.anchor_count)
            .sum::<usize>();
        let replacement_start = range.start;
        let new_node_metrics = replacement_nodes
            .iter()
            .map(|node| node.metrics)
            .collect::<Vec<_>>();
        let new_metrics = sum_node_metrics(&replacement_nodes);
        let new_anchor_count = replacement_nodes
            .iter()
            .map(|node| node.anchor_count)
            .sum::<usize>();

        self.nodes.splice(range, replacement_nodes);
        if self.nodes.is_empty() {
            self.nodes.push(PieceTreeInternalNode::default());
            self.nodes[0].recalculate();
        }

        self.metrics.saturating_sub_assign(old_metrics);
        self.metrics.add_assign(new_metrics);
        self.anchor_count = self
            .anchor_count
            .saturating_sub(old_anchor_count)
            .saturating_add(new_anchor_count);
        if old_node_metrics.len() == new_node_metrics.len() {
            for (offset, (old, new)) in old_node_metrics
                .into_iter()
                .zip(new_node_metrics)
                .enumerate()
            {
                self.node_metric_index
                    .update(replacement_start + offset, old, new);
            }
        } else {
            self.node_metric_index.rebuild(&self.nodes);
        }
    }
}

#[derive(Clone, Debug)]
pub struct PieceTreeLite {
    storage: PieceTreeStorage,
    root: PieceTreeRoot,
    runtime: PieceTreeRuntime,
    anchor_state: PieceTreeAnchorState,
}

#[derive(Clone, Copy, Debug, Default)]
struct LeafAddress {
    node_index: usize,
    leaf_index: usize,
    leaf_start_char: usize,
    leaf_start_newline: usize,
}

impl PieceTreeLite {
    #[cfg(test)]
    pub(crate) fn inject_read_failure_for_test(&self) {
        self.storage.inject_read_failure_for_test();
    }
    #[cfg(test)]
    pub(crate) fn lose_original_chunk_for_test(&mut self, byte: usize) {
        self.storage.lose_original_chunk_for_test(byte);
    }
    #[must_use]
    pub fn from_string(text: String) -> Self {
        let pieces = build_chunked_pieces(PieceBuffer::Original, 0, &text);
        let mut tree = Self {
            storage: PieceTreeStorage::from_original(text),
            root: build_root_from_pieces(pieces),
            runtime: PieceTreeRuntime::default(),
            anchor_state: PieceTreeAnchorState::default(),
        };
        tree.assign_missing_leaf_ids();
        tree
    }

    #[cfg(test)]
    pub(crate) fn add_storage_bytes(&self) -> usize {
        self.storage.add_bytes()
    }

    fn line_scan_start_for_leaf(
        leaf: &PieceTreeLeaf,
        address: LeafAddress,
        safe_offset: usize,
    ) -> (usize, usize, usize) {
        if leaf.piece_start_chars.is_empty() {
            return (0, address.leaf_start_newline, address.leaf_start_char);
        }

        let offset_in_leaf = safe_offset - address.leaf_start_char;
        let piece_index = leaf
            .piece_start_chars
            .partition_point(|&char_start| char_start <= offset_in_leaf)
            .saturating_sub(1);
        (
            piece_index,
            address.leaf_start_newline + leaf.piece_start_newlines[piece_index],
            address.leaf_start_char + leaf.piece_start_chars[piece_index],
        )
    }

    fn refresh_leaf_index_after_structure_change(&mut self) {
        self.anchor_state
            .refresh_leaf_index_after_structure_change(&self.root);
    }

    #[must_use]
    pub fn metrics(&self) -> PieceTreeMetrics {
        self.root.metrics
    }

    #[must_use]
    pub fn previews_for_matches(
        &self,
        ranges: &[Range<usize>],
        limit: usize,
    ) -> Vec<(usize, usize, String)> {
        preview::previews_for_matches(self, ranges, limit)
    }

    #[must_use]
    pub(crate) fn generation(&self) -> u64 {
        self.runtime.generation()
    }

    fn line_samples_for_piece(&self, piece: &Piece, piece_text: &str) -> Arc<Vec<PieceLineSample>> {
        let span = ByteSpan {
            buffer: piece.buffer,
            start_byte: piece.start_byte as u64,
            byte_len: piece.byte_len as u64,
            char_len: piece.char_len as u64,
        };
        self.runtime
            .line_samples(span, || build_line_samples(piece_text, piece.is_ascii))
    }

    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.root.metrics.bytes
    }

    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.root.metrics.chars
    }

    /// Drops the text that scans of this tree keep in memory; for a tree that
    /// is not scanned again.
    pub(crate) fn forget_scanned_text(&self) {
        self.storage.forget_scanned_text();
    }

    #[must_use]
    pub fn loaded_chunk_count(&self) -> usize {
        self.storage.loaded_chunk_count()
    }

    #[must_use]
    pub fn chunk_cache_bytes(&self) -> (usize, usize) {
        self.storage.chunk_cache_bytes()
    }

    #[must_use]
    pub fn chunk_cache_limit(&self) -> usize {
        self.storage.chunk_cache_limit()
    }

    #[must_use]
    pub(crate) fn normalize_char_range(&self, range_chars: Range<usize>) -> Range<usize> {
        let start = range_chars.start.min(self.len_chars());
        let end = range_chars.end.min(self.len_chars());
        if start <= end { start..end } else { end..start }
    }

    #[must_use]
    pub fn char_cursor(&self, offset_chars: usize) -> PieceTreeCharCursor<'_> {
        PieceTreeCharCursor::new(self, offset_chars)
    }

    #[must_use]
    pub(crate) fn char_at(&self, offset_chars: usize) -> Option<char> {
        let _pin = self
            .pin_range(offset_chars.min(self.len_chars())..offset_chars.min(self.len_chars()))
            .ok()?;
        if offset_chars >= self.len_chars() || self.root.nodes.is_empty() {
            return None;
        }

        let address = self.find_leaf_for_char_offset(offset_chars);
        let (piece, offset_in_piece) = self.piece_at_char_offset(address, offset_chars)?;
        let piece_text = self.piece_text(piece);

        if piece.is_ascii {
            piece_text
                .as_bytes()
                .get(offset_in_piece)
                .map(|byte| *byte as char)
        } else {
            piece_text.chars().nth(offset_in_piece)
        }
    }

    #[must_use]
    pub fn line_info(&self, target_line: usize) -> PieceTreeLineInfo {
        let (start_char, char_len) = self.line_lookup(target_line);
        PieceTreeLineInfo {
            line_index: target_line.min(self.root.metrics.newlines),
            start_char,
            char_len,
        }
    }

    #[must_use]
    pub(crate) fn line_lookup(&self, target_line: usize) -> (usize, usize) {
        if self.len_chars() == 0 {
            return (0, 0);
        }

        let safe_line = target_line.min(self.root.metrics.newlines);
        let address = self.find_leaf_for_line_index(safe_line);
        line_lookup_in_leaves(self, address, safe_line)
    }

    #[must_use]
    pub(crate) fn line_index_at_offset(&self, offset_chars: usize) -> usize {
        if self.len_chars() == 0 {
            return 0;
        }

        let safe_offset = offset_chars.min(self.len_chars());
        let address = self.find_leaf_for_char_offset(safe_offset);
        let leaf = &self.root.nodes[address.node_index].leaves[address.leaf_index];
        let (piece_skip, current_line, current_char) =
            Self::line_scan_start_for_leaf(leaf, address, safe_offset);

        self.line_index_from_piece_scan(leaf, piece_skip, current_line, current_char, safe_offset)
    }

    fn line_index_from_piece_scan(
        &self,
        leaf: &PieceTreeLeaf,
        piece_skip: usize,
        mut current_line: usize,
        mut current_char: usize,
        safe_offset: usize,
    ) -> usize {
        for piece in leaf.pieces.iter().skip(piece_skip) {
            let piece_end = current_char + piece.char_len;
            if safe_offset > piece_end {
                current_line += piece.newline_count;
                current_char = piece_end;
                continue;
            }

            let local_target = safe_offset.saturating_sub(current_char);
            let piece_text = self.piece_text(piece);
            let mut byte_start = 0usize;
            if piece.newline_count >= LINE_SAMPLE_STRIDE {
                let samples = self.line_samples_for_piece(piece, &piece_text);
                let sample_count =
                    samples.partition_point(|sample| (sample.char_offset as usize) < local_target);
                if sample_count > 0 {
                    let sample = samples[sample_count - 1];
                    current_line += sample_count * LINE_SAMPLE_STRIDE;
                    current_char += sample.char_offset as usize + 1;
                    byte_start = sample.byte_offset as usize + 1;
                }
            }

            return current_line
                + piece_text[byte_start..]
                    .chars()
                    .take(safe_offset.saturating_sub(current_char))
                    .filter(|&ch| ch == '\n')
                    .count();
        }

        current_line
    }

    #[must_use]
    pub(crate) fn extract_text(&self) -> String {
        // Fast path: no edits have been made, original covers the whole buffer.
        if self.storage.add_is_empty()
            && self.root.metrics.bytes == self.storage.original_len()
            && let Some(text) = self.storage.owned_original_text()
        {
            return text.to_owned();
        }
        self.extract_range(0..self.len_chars())
    }

    #[must_use]
    pub(crate) fn borrow_range(&self, range_chars: Range<usize>) -> Option<PieceTreeText<'_>> {
        let normalized = self.normalize_char_range(range_chars);
        if normalized.is_empty() {
            return Some(PieceTreeText::borrowed(""));
        }

        let mut spans = self.spans_for_range(normalized.clone());
        let first = spans.next()?;
        if first.char_start != normalized.start || first.char_len != normalized.len() {
            return None;
        }
        if spans.next().is_some() {
            return None;
        }

        Some(first.text)
    }

    #[must_use]
    pub fn extract_range(&self, range_chars: Range<usize>) -> String {
        self.extract_range_with_capacity(range_chars, 0)
    }

    #[must_use]
    pub(crate) fn extract_range_with_capacity(
        &self,
        range_chars: Range<usize>,
        capacity: usize,
    ) -> String {
        let mut result = String::with_capacity(capacity);
        for span in self.spans_for_range(range_chars) {
            result.push_str(&span.text);
        }
        result
    }

    #[must_use]
    pub(crate) fn extract_range_bounded(
        &self,
        range_chars: Range<usize>,
        max_chars: usize,
    ) -> (String, bool) {
        if max_chars == 0 {
            return (
                String::new(),
                !self.normalize_char_range(range_chars).is_empty(),
            );
        }

        let mut remaining = max_chars;
        let mut result = String::new();
        let mut truncated = false;

        for span in self.spans_for_range(range_chars) {
            if remaining == 0 {
                truncated = true;
                break;
            }

            if span.char_len <= remaining {
                result.push_str(&span.text);
                remaining -= span.char_len;
                continue;
            }

            let byte_end = byte_index_for_char_offset(&span.text, remaining);
            result.push_str(&span.text[..byte_end]);
            truncated = true;
            break;
        }

        (result, truncated)
    }

    fn piece_at_char_offset(
        &self,
        address: LeafAddress,
        offset_chars: usize,
    ) -> Option<(&Piece, usize)> {
        let leaf = self
            .root
            .nodes
            .get(address.node_index)?
            .leaves
            .get(address.leaf_index)?;
        let offset_in_leaf = offset_chars.saturating_sub(address.leaf_start_char);
        let piece_index = leaf
            .piece_start_chars
            .partition_point(|&char_start| char_start <= offset_in_leaf)
            .saturating_sub(1);
        let piece = leaf.pieces.get(piece_index)?;
        let offset_in_piece = offset_in_leaf.saturating_sub(leaf.piece_start_chars[piece_index]);
        Some((piece, offset_in_piece))
    }
}
