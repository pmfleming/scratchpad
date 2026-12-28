//! The formatting keys: bold, italic and links, with Markdown on and outside
//! code. They act on the selection, or at the caret, in one undo step.

use super::super::types::{CharCursor, CursorRange};
use super::apply_edits;
use super::line_break::{LineKind, line_kind};
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::domain::markdown::{
    AtCaret, DocumentFences, Emphasis, InSelection, MarkerEdit, address, address_at, content_start,
    emphasis_at_caret, emphasis_in, escaped_label, is_in_code, link_around, link_to, touches_code,
    touches_link, trimmed, widen_over_escapes, word_around,
};
use crate::app::domain::{BufferState, PieceSource};
use std::borrow::Cow;
use std::ops::Range;

/// The keys do nothing on more text than this.
const MAX_CHARS: usize = 64 * 1024;
const MAX_LINES: usize = 256;

/// A line, or the table cell of one, and what is selected of it.
struct Piece {
    /// Document char where `text` starts.
    start: usize,
    text: String,
    /// Bytes of `text`.
    selected: Range<usize>,
}

impl Piece {
    fn char_at(&self, byte: usize) -> usize {
        self.start + self.text[..byte].chars().count()
    }

    fn edits<'t>(&self, edits: &[(Range<usize>, &'t str)]) -> Vec<(Range<usize>, Cow<'t, str>)> {
        let place = |(range, text): &(Range<usize>, &'t str)| {
            let range = self.char_at(range.start)..self.char_at(range.end);
            (range, Cow::Borrowed(*text))
        };
        edits.iter().map(place).collect()
    }
}

/// Switches `emphasis` on or off. `None`, with nothing changed, where it
/// does not apply or the text cannot be read.
pub(in crate::app::ui::editor_content::native_editor) fn apply_emphasis(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    fences: &mut DocumentFences,
    emphasis: Emphasis,
) -> Option<CursorRange> {
    let pieces = selected_pieces(buffer, cursor, fences)?;
    if !cursor.is_empty() {
        return apply_to_selection(buffer, cursor, &pieces, emphasis);
    }
    let piece = pieces.first()?;
    let caret = cursor.primary.index;
    let edits = match emphasis_at_caret(&piece.text, piece.selected.start, emphasis) {
        AtCaret::Goes(byte) => return Some(caret_at(piece.char_at(byte))),
        AtCaret::Edits(edits) => piece.edits(&edits),
        AtCaret::Opens => {
            let marker = emphasis.marker();
            let next = caret_at(caret + marker.len());
            let pair = Cow::Owned(marker.repeat(2));
            return apply(buffer, cursor, vec![(caret..caret, pair)], next);
        }
    };
    let next = moved(cursor, &edits);
    apply(buffer, cursor, edits, next)
}

fn apply_to_selection(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    pieces: &[Piece],
    emphasis: Emphasis,
) -> Option<CursorRange> {
    let mut on: Vec<(&Piece, Vec<MarkerEdit>)> = Vec::new();
    let mut off = Vec::new();
    for piece in pieces {
        match emphasis_in(&piece.text, piece.selected.clone(), emphasis) {
            Some(InSelection::On(edits)) => on.push((piece, edits)),
            Some(InSelection::Off(edits)) => off.push((piece, edits)),
            None => {}
        }
    }
    // Lines that have it already keep it until all of them do.
    let changed = if off.is_empty() { on } else { off };
    let edits: Vec<_> = changed
        .iter()
        .flat_map(|(piece, edits)| piece.edits(edits))
        .collect();
    let next = moved(cursor, &edits);
    apply(buffer, cursor, edits, next)
}

/// Makes a link of the selection or of the word at the caret, and leaves the
/// caret where its address or, if that is there, its text is to go. In a
/// link, selects its address.
pub(in crate::app::ui::editor_content::native_editor) fn apply_link(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    fences: &mut DocumentFences,
) -> Option<CursorRange> {
    let piece = &selected_piece(buffer, cursor, fences)?;
    let at = piece.selected.start;
    let text = if cursor.is_empty() {
        word_around(&piece.text, at).unwrap_or(at..at)
    } else {
        trimmed(&piece.text, piece.selected.clone())?
    };
    if let Some(link) = link_around(&piece.text, &text) {
        // Its address is selected, for another to be typed or pasted.
        return Some(CursorRange {
            primary: CharCursor::new(piece.char_at(link.address.end)),
            secondary: CharCursor::new(piece.char_at(link.address.start)),
        });
    }
    let selected = &piece.text[text.clone()];
    let is_address = address(selected).is_some();
    if is_in_code(&piece.text, &text) || !is_address && touches_link(&piece.text, &text) {
        return None;
    }
    let (link, caret) = if selected.is_empty() {
        ("[]()".to_owned(), 1)
    } else if is_address {
        (link_to("", selected), 1)
    } else {
        let label = escaped_label(selected);
        let caret = label.chars().count() + 3;
        (format!("[{label}]()"), caret)
    };
    let range = piece.char_at(text.start)..piece.char_at(text.end);
    let next = caret_at(range.start + caret);
    apply(buffer, cursor, vec![(range, Cow::Owned(link))], next)
}

/// Makes a link to `pasted` of the selected text. `None`: `pasted` is no
/// address, or the selection cannot be the text of a link, and it is to be
/// pasted as it is.
pub(in crate::app::ui::editor_content::native_editor) fn apply_link_paste(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    fences: &mut DocumentFences,
    pasted: &str,
) -> Option<CursorRange> {
    let to = address(pasted).filter(|_| !cursor.is_empty())?;
    let piece = &selected_piece(buffer, cursor, fences)?;
    // The line break after it would be left behind.
    if cursor.sorted_indices().1 > piece.char_at(piece.text.len()) {
        return None;
    }
    let text = trimmed(&piece.text, piece.selected.clone())?;
    let label = &piece.text[text.clone()];
    let kept = touches_code(&piece.text, &text) || touches_link(&piece.text, &text);
    if address(label).is_some() || kept {
        return None;
    }
    let link = link_to(label, to);
    let range = piece.char_at(text.start)..piece.char_at(text.end);
    let next = caret_at(range.start + link.chars().count());
    let edits = &mut [(range, Cow::Owned(link))];
    apply_edits(buffer, edits, (*cursor, next), PieceSource::Paste).then_some(next)
}

/// Where the link that holds char `index` of the document leads.
pub(in crate::app::ui::editor_content::native_editor) fn link_address_at(
    buffer: &mut BufferState,
    fences: &mut DocumentFences,
    index: usize,
) -> Option<String> {
    let at = CursorRange::one(CharCursor::new(index));
    let piece = selected_piece(buffer, &at, fences)?;
    address_at(&piece.text, piece.selected.start).map(Cow::into_owned)
}

/// The piece of a selection that is on one line.
fn selected_piece(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    fences: &mut DocumentFences,
) -> Option<Piece> {
    let (first, last) = selected_lines(buffer.document().piece_tree(), cursor)?;
    if first != last {
        return None;
    }
    selected_pieces(buffer, cursor, fences)?.pop()
}

/// The first and the last line with a selected character.
fn selected_lines(tree: &PieceTreeLite, cursor: &CursorRange) -> Option<(usize, usize)> {
    let (start, end) = cursor.sorted_indices();
    let first = tree.try_line_index_at_offset(start).ok()?;
    let last = tree.try_line_index_at_offset(end).ok()?;
    let at_start = last > first && tree.try_line_info(last).ok()?.start_char == end;
    Some((first, last - usize::from(at_start)))
}

/// The lines of the selection that can be formatted, without the markers
/// they start with. In a table, a selection inside one cell.
fn selected_pieces(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    fences: &mut DocumentFences,
) -> Option<Vec<Piece>> {
    let (start, end) = cursor.sorted_indices();
    if end - start > MAX_CHARS {
        return None;
    }
    fences.catch_up(buffer.document_mut());
    let tree = buffer.document().piece_tree();
    let _pin = tree.pin_range(start..end).ok()?;
    let (first, last) = selected_lines(tree, cursor)?;
    if last - first >= MAX_LINES {
        return None;
    }
    let mut pieces = Vec::new();
    let mut read = 0;
    for line in first..=last {
        let info = tree.try_line_info(line).ok()?;
        read += info.char_len;
        if read > 2 * MAX_CHARS {
            return None;
        }
        let kind = line_kind(fences, tree, line);
        if matches!(kind, LineKind::Text | LineKind::Other) {
            pieces.extend(piece_of(tree, fences, line, start..end)?);
        }
    }
    Some(pieces)
}

/// The part of `line` that `selected`, chars of the document, is in. The
/// inner `None`: none that can be formatted.
fn piece_of(
    tree: &PieceTreeLite,
    fences: &mut DocumentFences,
    line: usize,
    selected: Range<usize>,
) -> Option<Option<Piece>> {
    let info = tree.try_line_info(line).ok()?;
    let text = tree
        .try_extract_range(info.start_char..info.start_char + info.char_len)
        .ok()?;
    let text = text.trim_end_matches(['\r', '\n']);
    let local = |index: usize| index.saturating_sub(info.start_char);
    let selected = local(selected.start)..local(selected.end);
    if let Some(table) = fences.table_at_line(tree, line) {
        if splits_escape(text, selected.clone()) {
            return Some(None);
        }
        let row = table.rows().get(line - table.first_line())?;
        let cell = row
            .cells()
            .iter()
            .map(|cell| cell.chars.clone())
            .find(|cell| cell.start <= selected.start && selected.end <= cell.end);
        let piece = cell.map(|cell| Piece {
            start: info.start_char + cell.start,
            text: text.chars().skip(cell.start).take(cell.len()).collect(),
            selected: selected.start - cell.start..selected.end - cell.start,
        });
        return Some(piece.map(in_bytes));
    }
    let mut piece = in_bytes(Piece {
        start: info.start_char,
        text: text.to_owned(),
        selected,
    });
    let content = content_start(text);
    if !piece.selected.is_empty() {
        let start = piece.selected.start.max(content);
        piece.selected = start..piece.selected.end.max(start);
    }
    Some(Some(piece))
}

/// Whether an end of `selected`, chars of a table row, is between a pipe and
/// the backslash that makes it text. A marker there would part the cell.
fn splits_escape(row: &str, selected: Range<usize>) -> bool {
    let one = |at: usize| at.saturating_sub(1)..at;
    let splits = |at: usize| at > 0 && widen_over_escapes(row, one(at)).end > at;
    splits(selected.start) || splits(selected.end)
}

/// `piece` with its selection, given in chars, in bytes.
fn in_bytes(mut piece: Piece) -> Piece {
    let byte = |at: usize| {
        let mut starts = piece.text.char_indices().map(|(byte, _)| byte);
        starts.nth(at).unwrap_or(piece.text.len())
    };
    piece.selected = byte(piece.selected.start)..byte(piece.selected.end);
    piece
}

fn caret_at(index: usize) -> CursorRange {
    CursorRange::one(CharCursor::new(index))
}

fn apply(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    mut edits: Vec<(Range<usize>, Cow<'_, str>)>,
    next: CursorRange,
) -> Option<CursorRange> {
    if edits.is_empty() {
        return None;
    }
    edits.reverse();
    apply_edits(buffer, &mut edits, (*cursor, next), PieceSource::Edit).then_some(next)
}

/// `cursor` after `edits`, in order: the same text is selected, without the
/// markers put around it.
fn moved(cursor: &CursorRange, edits: &[(Range<usize>, Cow<'_, str>)]) -> CursorRange {
    let (start, _) = cursor.sorted_indices();
    let place = |index: usize| {
        let starts = index == start;
        let mut place = index;
        for (range, text) in edits {
            if range.end < index || range.end == index && (starts || !range.is_empty()) {
                place = place + text.len() - range.len();
            } else if range.start < index {
                place -= index - range.start;
            }
        }
        CharCursor::new(place)
    };
    CursorRange {
        primary: place(cursor.primary.index),
        secondary: place(cursor.secondary.index),
    }
}
