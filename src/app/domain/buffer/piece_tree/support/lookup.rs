use super::super::{
    LINE_SAMPLE_STRIDE, LeafAddress, Piece, PieceTreeLeaf, PieceTreeLite, PieceTreeMetrics,
};

/// Characters per line from which finding the line breaks first is faster than
/// walking the text. It loses where there are fewer than about eight.
const LONG_LINE_CHARS: usize = 16;

pub(in crate::app::domain::buffer::piece_tree) fn line_lookup_in_leaves(
    tree: &PieceTreeLite,
    address: LeafAddress,
    safe_line: usize,
) -> (usize, usize) {
    let mut cursor = LineLookupCursor::new(address);
    let mut first_leaf = address.leaf_index;

    for node in tree.root.nodes.iter().skip(address.node_index) {
        // Only the first node is entered at a leaf other than its first.
        let leaf_start = std::mem::take(&mut first_leaf);
        if leaf_start == 0 && cursor.advance_over(node.metrics, safe_line) {
            continue;
        }

        for leaf in node.leaves.iter().skip(leaf_start) {
            if let Some(line_info) = scan_leaf_for_line_lookup(tree, leaf, safe_line, &mut cursor) {
                return line_info;
            }
        }
    }

    cursor.line_info()
}

struct LineLookupCursor {
    current_line: usize,
    line_start: usize,
    current_char: usize,
    current_len: usize,
}

impl LineLookupCursor {
    fn new(address: LeafAddress) -> Self {
        Self {
            current_line: address.leaf_start_newline,
            line_start: address.leaf_start_char,
            current_char: address.leaf_start_char,
            current_len: 0,
        }
    }

    fn line_info(&self) -> (usize, usize) {
        (self.line_start, self.current_len)
    }

    /// Nodes, leaves and pieces share the same two metric-only fast paths.
    /// A span ending on the target line must still be scanned to locate its start.
    fn advance_over(&mut self, metrics: PieceTreeMetrics, target_line: usize) -> bool {
        if self.current_line < target_line && self.current_line + metrics.newlines < target_line {
            self.current_line += metrics.newlines;
        } else if self.current_line == target_line && metrics.newlines == 0 {
            self.current_len += metrics.chars;
        } else {
            return false;
        }
        self.current_char += metrics.chars;
        true
    }
}

fn scan_leaf_for_line_lookup(
    tree: &PieceTreeLite,
    leaf: &PieceTreeLeaf,
    safe_line: usize,
    cursor: &mut LineLookupCursor,
) -> Option<(usize, usize)> {
    if cursor.advance_over(leaf.metrics, safe_line) {
        return None;
    }
    for piece in &leaf.pieces {
        if cursor.advance_over(piece.metrics(), safe_line) {
            continue;
        }

        let piece_text = tree.piece_text(piece);
        let byte_start = apply_piece_line_sample(tree, piece, &piece_text, safe_line, cursor);
        let text = &piece_text[byte_start..];
        let found = if piece.char_len < LONG_LINE_CHARS * piece.newline_count {
            scan_piece_for_line_lookup(text, safe_line, cursor)
        } else {
            find_line_between_newlines(text, piece.is_ascii, safe_line, cursor)
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

fn apply_piece_line_sample(
    tree: &PieceTreeLite,
    piece: &Piece,
    piece_text: &str,
    safe_line: usize,
    cursor: &mut LineLookupCursor,
) -> usize {
    if piece.newline_count < LINE_SAMPLE_STRIDE {
        return 0;
    }
    let lines_needed = safe_line.saturating_sub(cursor.current_line);
    let samples = tree.line_samples_for_piece(piece, piece_text);
    let sample_count = (lines_needed / LINE_SAMPLE_STRIDE).min(samples.len());
    if sample_count == 0 {
        return 0;
    }

    let sample = samples[sample_count - 1];
    cursor.current_line += sample_count * LINE_SAMPLE_STRIDE;
    cursor.current_char += sample.char_offset as usize + 1;
    cursor.line_start = cursor.current_char;
    cursor.current_len = 0;
    sample.byte_offset as usize + 1
}

fn scan_piece_for_line_lookup(
    piece_text: &str,
    safe_line: usize,
    cursor: &mut LineLookupCursor,
) -> Option<(usize, usize)> {
    for ch in piece_text.chars() {
        if cursor.current_line == safe_line {
            if ch == '\n' {
                return Some(cursor.line_info());
            }
            cursor.current_len += 1;
        } else if ch == '\n' {
            cursor.current_line += 1;
            cursor.line_start = cursor.current_char + 1;
            cursor.current_len = 0;
        }
        cursor.current_char += 1;
    }
    None
}

/// The same as `scan_piece_for_line_lookup`, for longer lines: looks for the
/// line breaks in the bytes, then counts the characters up to the line and in it.
/// Its own function, so that the walk over short lines stays as fast as alone.
#[inline(never)]
fn find_line_between_newlines(
    piece_text: &str,
    is_ascii: bool,
    safe_line: usize,
    cursor: &mut LineLookupCursor,
) -> Option<(usize, usize)> {
    let count = |text: &str| {
        if is_ascii {
            text.len()
        } else {
            text.chars().count()
        }
    };
    let mut newlines = memchr::memchr_iter(b'\n', piece_text.as_bytes());
    let mut start = 0;
    while cursor.current_line < safe_line
        && let Some(newline) = newlines.next()
    {
        cursor.current_line += 1;
        start = newline + 1;
    }
    if start > 0 {
        cursor.current_char += count(&piece_text[..start]);
        cursor.line_start = cursor.current_char;
        cursor.current_len = 0;
    }
    let end = newlines.next();
    let in_line = count(&piece_text[start..end.unwrap_or(piece_text.len())]);
    cursor.current_len += in_line;
    cursor.current_char += in_line;
    end.map(|_| cursor.line_info())
}
