use super::characters;
use super::layout::ready_or_awaited;
use super::types::{CharCursor, CursorRange};
use super::word_boundary;
use crate::app::domain::buffer::{PieceTreeLite, TextHistoryEvent, TextPin};
use crate::app::domain::{BufferState, PieceSource};
use crate::app::services::settings_store::IndentationStyle;
use std::borrow::Cow;

mod format;
mod line_break;
mod list_nesting;
pub(super) use format::{apply_emphasis, apply_link, apply_link_paste, link_address_at};
pub(super) use line_break::apply_line_break;
pub(super) use list_nesting::apply_list_nesting;

/// Read requirements collected without cloning events or holding egui's input
/// lock while pinning storage. Every input event is inspected once.
#[derive(Default)]
pub(super) struct InputRead {
    indent: bool,
    /// The start of the caret's line.
    line: bool,
    read: bool,
    bulk: bool,
}
impl InputRead {
    pub(super) fn from_events<'e>(
        events: impl IntoIterator<Item = &'e eframe::egui::Event>,
    ) -> Self {
        use eframe::egui::{Event, Key};
        let mut needs = Self::default();
        for event in events {
            match event {
                Event::Text(text)
                | Event::Paste(text)
                | Event::Ime(eframe::egui::ImeEvent::Commit(text)) => {
                    needs.read = true;
                    needs.bulk |= text.len() >= crate::app::domain::buffer::BULK_TEXT_BYTES;
                }
                Event::Copy | Event::Cut => needs.read = true,
                Event::Key {
                    key, pressed: true, ..
                } => {
                    needs.read = true;
                    needs.indent |= *key == Key::Tab;
                    needs.line |= matches!(key, Key::Tab | Key::Enter);
                }
                _ => {}
            }
        }
        needs
    }
    /// `Err` with [`std::io::ErrorKind::WouldBlock`] while the disk has not
    /// delivered the text yet.
    pub(super) fn pin(
        self,
        buffer: &BufferState,
        cursor: &CursorRange,
    ) -> std::io::Result<Option<TextPin>> {
        if !self.read || self.bulk || buffer.is_preparing_text() {
            return Ok(None);
        }
        let (start, end) = cursor.sorted_indices();
        let selection = start..end;
        if selection.len() >= crate::app::domain::buffer::BULK_TEXT_BYTES / 4 {
            return Ok(None);
        }
        let tree = buffer.document().piece_tree();
        let mut pin = pin_ready_range(tree, selection)?;
        if self.line {
            pin.extend(pin_line_head(tree, start)?);
        }
        if self.indent {
            if indentation_needs_preparation(buffer, cursor) {
                return Ok(None);
            }
            pin.extend(pin_ready_range(tree, indentation_range(buffer, cursor))?);
        }
        Ok(Some(pin))
    }
}

/// Keeps the start of the line `caret` is in in memory once it is there.
fn pin_line_head(tree: &PieceTreeLite, caret: usize) -> std::io::Result<TextPin> {
    let line = tree.try_line_index_at_offset(caret)?;
    ready_or_awaited(tree.lines_ready(line..line, &mut TextPin::default()))?;
    let mut pin = tree.pin_lines(line..line)?;
    pin.extend(pin_ready_range(tree, line_break::line_head(tree, caret)?)?);
    Ok(pin)
}

/// Keeps the text of `range` in memory once all of it is there.
fn pin_ready_range(
    tree: &PieceTreeLite,
    range: std::ops::Range<usize>,
) -> std::io::Result<TextPin> {
    ready_or_awaited(tree.range_ready(range.clone(), &mut TextPin::default()))?;
    tree.pin_range(range)
}

fn is_wordwise_modifier(modifiers: &eframe::egui::Modifiers) -> bool {
    modifiers.alt || modifiers.ctrl
}

/// Replaces the selection with `text` (line endings converted to the
/// document's). Returns the caret after it, or `None` with nothing changed
/// when the text cannot be read.
pub(super) fn apply_text_insert_with_source(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    text: &str,
    source: PieceSource,
) -> Option<CursorRange> {
    let (start, end) = cursor.sorted_indices();
    let normalized = normalize_line_endings(text, buffer.document().preferred_line_ending_str());
    let new_cursor = CursorRange::one(CharCursor::new(start + normalized.chars().count()));
    apply_replacement(buffer, cursor, start..end, normalized, new_cursor, source)
        .then_some(new_cursor)
}

/// Replaces document chars `range` with `text`, exactly as given (no line
/// ending conversion), as one undo operation from `previous` to `next`.
/// False, with nothing changed (text, history or selection), when the text
/// cannot be read.
#[must_use]
pub(super) fn apply_replacement(
    buffer: &mut BufferState,
    previous: &CursorRange,
    range: std::ops::Range<usize>,
    text: Cow<'_, str>,
    next: CursorRange,
    source: PieceSource,
) -> bool {
    apply_edits(buffer, &mut [(range, text)], (*previous, next), source)
}

/// Applies `edits` (descending, non-overlapping) as one undo operation, all
/// or nothing; see [`apply_replacement`].
#[must_use]
fn apply_edits(
    buffer: &mut BufferState,
    edits: &mut [(std::ops::Range<usize>, Cow<'_, str>)],
    selections: (CursorRange, CursorRange),
    source: PieceSource,
) -> bool {
    let applied = buffer
        .document_mut()
        .replace_ranges_exact_with_undo(edits, selections, source);
    if applied {
        buffer.note_text_history_event(TextHistoryEvent::Edit);
    }
    applied
}

pub(super) fn apply_backspace(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    modifiers: &eframe::egui::Modifiers,
) -> Option<CursorRange> {
    let (start, end) = cursor.sorted_indices();
    if start < end {
        return apply_delete_selection(buffer, cursor);
    }
    if start == 0 {
        return Some(*cursor);
    }

    let delete_start = if is_wordwise_modifier(modifiers) {
        word_boundary::find_word_boundary_left(buffer.document().piece_tree(), start)
    } else {
        characters::before_backspace(buffer.document().piece_tree(), start)
    };

    apply_char_delete(buffer, cursor, delete_start, start, false)
}

pub(super) fn apply_delete(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    modifiers: &eframe::egui::Modifiers,
) -> Option<CursorRange> {
    let (start, end) = cursor.sorted_indices();
    let total = buffer.current_file_length().chars;
    if start < end {
        return apply_delete_selection(buffer, cursor);
    }
    if start >= total {
        return Some(*cursor);
    }

    let delete_end = if is_wordwise_modifier(modifiers) {
        word_boundary::find_word_boundary_right(buffer.document().piece_tree(), start)
    } else {
        characters::next(buffer.document().piece_tree(), start)
    }
    .min(total);

    apply_char_delete(buffer, cursor, start, delete_end, true)
}

pub(super) fn apply_delete_selection(
    buffer: &mut BufferState,
    cursor: &CursorRange,
) -> Option<CursorRange> {
    let (start, end) = cursor.sorted_indices();
    delete_range(buffer, cursor, start, end, true)
}

pub(super) fn indentation_range(
    buffer: &BufferState,
    cursor: &CursorRange,
) -> std::ops::Range<usize> {
    let (start, end) = cursor.sorted_indices();
    let tree = buffer.document().piece_tree();
    let start = tree.line_info(tree.line_index_at_offset(start)).start_char;
    // Outdent may inspect a prefix beyond the selected endpoint.
    start..end.saturating_add(16).min(tree.len_chars())
}

pub(super) fn indentation_needs_preparation(buffer: &BufferState, cursor: &CursorRange) -> bool {
    let range = indentation_range(buffer, cursor);
    let tree = buffer.document().piece_tree();
    range.len() >= 64 * 1024
        || tree.line_index_at_offset(range.end) - tree.line_index_at_offset(range.start) > 256
}

pub(super) fn apply_indent(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    style: IndentationStyle,
    width: u8,
) -> Option<CursorRange> {
    let width = usize::from(width.clamp(1, 16));
    if selection_spans_lines(buffer, cursor) {
        let line_starts = selected_line_starts(buffer, cursor);
        let indentation = indentation_unit(style, width);
        return apply_indent_to_lines(buffer, cursor, &line_starts, &indentation);
    }

    let indentation = match style {
        IndentationStyle::TabCharacter => "\t".to_owned(),
        IndentationStyle::Spaces => {
            let column = visual_column_at_cursor(buffer, cursor.primary.index, width);
            " ".repeat(width - (column % width))
        }
    };
    apply_text_insert_with_source(buffer, cursor, &indentation, PieceSource::Edit)
}

pub(super) fn apply_outdent(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    width: u8,
) -> Option<CursorRange> {
    let width = usize::from(width.clamp(1, 16));
    let line_starts = if selection_spans_lines(buffer, cursor) {
        selected_line_starts(buffer, cursor)
    } else {
        vec![cursor_line_span(buffer, cursor.primary.index).0]
    };
    let mut removals = line_starts
        .into_iter()
        .filter_map(|line_start| {
            let line_info = buffer.document().piece_tree().line_info(
                buffer
                    .document()
                    .piece_tree()
                    .line_index_at_offset(line_start),
            );
            let line_end = line_start + line_info.char_len;
            let prefix = line_prefix(buffer, line_start, line_end, width);
            leading_outdent_width(&prefix, width).map(|len| (line_start, len))
        })
        .collect::<Vec<_>>();
    if removals.is_empty() {
        return None;
    }
    removals.sort_unstable_by_key(|(start, _)| *start);

    let next_cursor = transform_cursor_after_removals(*cursor, &removals);
    let mut edits: Vec<_> = removals
        .iter()
        .rev()
        .map(|&(line_start, chars)| (line_start..line_start + chars, Cow::Borrowed("")))
        .collect();
    apply_edits(
        buffer,
        &mut edits,
        (*cursor, next_cursor),
        PieceSource::Edit,
    )
    .then_some(next_cursor)
}

fn apply_indent_to_lines(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    line_starts: &[usize],
    indentation: &str,
) -> Option<CursorRange> {
    let indentation_chars = indentation.chars().count();
    let next_cursor = transform_cursor_after_insertions(*cursor, line_starts, indentation_chars);
    let mut edits: Vec<_> = line_starts
        .iter()
        .rev()
        .map(|&line_start| (line_start..line_start, Cow::Borrowed(indentation)))
        .collect();
    apply_edits(
        buffer,
        &mut edits,
        (*cursor, next_cursor),
        PieceSource::Edit,
    )
    .then_some(next_cursor)
}

fn indentation_unit(style: IndentationStyle, width: usize) -> String {
    match style {
        IndentationStyle::Spaces => " ".repeat(width),
        IndentationStyle::TabCharacter => "\t".to_owned(),
    }
}

fn selection_spans_lines(buffer: &BufferState, cursor: &CursorRange) -> bool {
    let (start, end) = cursor.sorted_indices();
    start < end
        && buffer.document().piece_tree().line_index_at_offset(start)
            != buffer.document().piece_tree().line_index_at_offset(end)
}

fn selected_line_starts(buffer: &BufferState, cursor: &CursorRange) -> Vec<usize> {
    let piece_tree = buffer.document().piece_tree();
    let (start, end) = cursor.sorted_indices();
    let first_line = piece_tree.line_index_at_offset(start);
    let mut last_line = piece_tree.line_index_at_offset(end);
    if end > start && piece_tree.line_info(last_line).start_char == end {
        last_line = last_line.saturating_sub(1).max(first_line);
    }
    (first_line..=last_line)
        .map(|line| piece_tree.line_info(line).start_char)
        .collect()
}

fn visual_column_at_cursor(buffer: &BufferState, caret: usize, tab_width: usize) -> usize {
    let (line_start, _) = cursor_line_span(buffer, caret);
    buffer
        .document()
        .piece_tree()
        .extract_range(line_start..caret)
        .chars()
        .fold(0, |column, ch| {
            if ch == '\t' {
                column + (tab_width - column % tab_width)
            } else {
                column + 1
            }
        })
}

fn transform_cursor_after_insertions(
    mut cursor: CursorRange,
    line_starts: &[usize],
    inserted_chars: usize,
) -> CursorRange {
    for endpoint in [&mut cursor.primary, &mut cursor.secondary] {
        let inserted_before = line_starts
            .iter()
            .filter(|&&start| start <= endpoint.index)
            .count();
        endpoint.index += inserted_before * inserted_chars;
    }
    cursor
}

fn transform_cursor_after_removals(
    mut cursor: CursorRange,
    removals: &[(usize, usize)],
) -> CursorRange {
    for endpoint in [&mut cursor.primary, &mut cursor.secondary] {
        let original = endpoint.index;
        let mut removed = 0usize;
        for &(start, len) in removals {
            if original <= start {
                break;
            }
            removed += (original - start).min(len);
        }
        endpoint.index = original.saturating_sub(removed);
    }
    cursor
}

fn cursor_line_span(buffer: &BufferState, caret: usize) -> (usize, usize) {
    let piece_tree = buffer.document().piece_tree();
    let line_index = piece_tree.line_index_at_offset(caret);
    let line_info = piece_tree.line_info(line_index);
    let line_start = line_info.start_char;
    (line_start, line_start + line_info.char_len)
}

fn line_prefix(buffer: &BufferState, line_start: usize, line_end: usize, width: usize) -> String {
    buffer
        .document()
        .piece_tree()
        .extract_range_bounded(line_start..line_end, width)
        .0
}

fn leading_outdent_width(line_prefix: &str, width: usize) -> Option<usize> {
    match line_prefix.chars().next()? {
        '\t' => Some(1),
        ' ' => Some(
            line_prefix
                .chars()
                .take(width)
                .take_while(|&ch| ch == ' ')
                .count(),
        )
        .filter(|&count| count > 0),
        _ => None,
    }
}

/// Deletes the selection; returns the caret after it and the deleted text,
/// or `None` with nothing changed when the text cannot be read.
pub(super) fn apply_cut(
    buffer: &mut BufferState,
    cursor: &CursorRange,
) -> Option<(CursorRange, String)> {
    let (start, end) = cursor.sorted_indices();
    let tree = buffer.document().piece_tree();
    let _pin = tree.pin_range(start..end).ok()?;
    let text = tree.extract_range_with_capacity(start..end, end - start);
    let next = delete_range_with_source(buffer, cursor, start, end, true, PieceSource::Cut)?;
    Some((next, text))
}

fn apply_char_delete(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    delete_start: usize,
    delete_end: usize,
    prefer_next_row: bool,
) -> Option<CursorRange> {
    delete_range(buffer, cursor, delete_start, delete_end, prefer_next_row)
}

fn delete_range(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    start: usize,
    end: usize,
    prefer_next_row: bool,
) -> Option<CursorRange> {
    delete_range_with_source(
        buffer,
        cursor,
        start,
        end,
        prefer_next_row,
        PieceSource::Edit,
    )
}

fn delete_range_with_source(
    buffer: &mut BufferState,
    cursor: &CursorRange,
    start: usize,
    end: usize,
    prefer_next_row: bool,
    source: PieceSource,
) -> Option<CursorRange> {
    let new_cursor = CursorRange::one(CharCursor {
        index: start,
        prefer_next_row,
    });
    let mut edit = [(start..end, Cow::Borrowed(""))];
    apply_edits(buffer, &mut edit, (*cursor, new_cursor), source).then_some(new_cursor)
}

fn normalize_line_endings<'a>(text: &'a str, preferred: &str) -> Cow<'a, str> {
    if !text.contains('\n') && !text.contains('\r') {
        return Cow::Borrowed(text);
    }
    if preferred == "\n" && !text.contains('\r') {
        return Cow::Borrowed(text);
    }

    let mut result = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        push_normalized_line_char(&mut result, ch, &mut chars, preferred);
    }
    Cow::Owned(result)
}

fn push_normalized_line_char(
    result: &mut String,
    ch: char,
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    preferred: &str,
) {
    match ch {
        '\r' => {
            consume_lf_after_cr(chars);
            result.push_str(preferred);
        }
        '\n' => result.push_str(preferred),
        _ => result.push(ch),
    }
}

fn consume_lf_after_cr(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    if chars.peek() == Some(&'\n') {
        chars.next();
    }
}

#[cfg(test)]
mod fault_tests;

#[cfg(test)]
mod tests {
    use super::{
        BufferState, CharCursor, CursorRange, apply_backspace, apply_cut, apply_delete,
        apply_delete_selection, apply_indent, apply_outdent, apply_text_insert_with_source,
    };
    use crate::app::domain::PieceSource;
    use crate::app::services::settings_store::IndentationStyle;
    use eframe::egui;

    fn buffer(text: &str) -> BufferState {
        BufferState::new("sample.txt".to_owned(), text.to_owned(), None)
    }

    fn cursor(index: usize) -> CursorRange {
        CursorRange::one(CharCursor::new(index))
    }

    fn selection(start: usize, end: usize) -> CursorRange {
        CursorRange::two(start, end)
    }

    fn modifiers(mut set: impl FnMut(&mut egui::Modifiers)) -> egui::Modifiers {
        let mut modifiers = egui::Modifiers::default();
        set(&mut modifiers);
        modifiers
    }

    #[test]
    fn insert_replaces_selection_and_records_deleted_text() {
        let mut buffer = buffer("hello world");
        let next = apply_text_insert_with_source(
            &mut buffer,
            &selection(6, 11),
            "there",
            PieceSource::Edit,
        )
        .unwrap();

        assert_eq!(buffer.text(), "hello there");
        assert_eq!(next, cursor(11));
        let record = buffer.document().latest_operation_record().unwrap();
        assert_eq!(record.previous_selection, selection(6, 11));
        assert_eq!(record.next_selection, cursor(11));
        assert_eq!(record.edits[0].start_char, 6);
        assert_eq!(record.edits[0].deleted_text, "world");
        assert_eq!(record.edits[0].inserted_text, "there");
    }

    #[test]
    fn pasted_newlines_follow_buffer_preferred_line_ending() {
        let mut buffer = buffer("alpha\r\nomega");

        apply_text_insert_with_source(&mut buffer, &cursor(7), "beta\ngamma", PieceSource::Paste);

        assert_eq!(buffer.text(), "alpha\r\nbeta\r\ngammaomega");
        assert_eq!(
            buffer.document().history_entries().last().unwrap().source,
            PieceSource::Paste
        );
    }

    #[test]
    fn backspace_deletes_previous_scalar_value() {
        let mut buffer = buffer("a😀b");

        let next = apply_backspace(&mut buffer, &cursor(2), &egui::Modifiers::default()).unwrap();

        assert_eq!(buffer.text(), "ab");
        assert_eq!(next, cursor(1));
        assert_eq!(
            buffer.document().latest_operation_record().unwrap().edits[0].deleted_text,
            "😀"
        );
    }

    #[test]
    fn delete_removes_next_scalar_value() {
        let mut buffer = buffer("a😀b");

        let next = apply_delete(&mut buffer, &cursor(1), &egui::Modifiers::default()).unwrap();

        assert_eq!(buffer.text(), "ab");
        assert_eq!(next.primary.index, 1);
        assert!(next.primary.prefer_next_row);
    }

    #[test]
    fn a_character_of_several_chars_is_deleted_whole_and_undone_whole() {
        let family = "👩\u{200d}👩\u{200d}👧";
        let none = egui::Modifiers::default();
        for character in [family, "e\u{301}", "🇳🇱", "\r\n"] {
            let text = format!("a{character}b");
            let end = 1 + character.chars().count();
            let mut buffer = buffer(&text);
            let next = apply_backspace(&mut buffer, &cursor(end), &none).unwrap();
            assert_eq!((buffer.text().as_str(), next), ("ab", cursor(1)));
            assert_eq!(buffer.undo_last_text_operation(), Some(cursor(end)));
            assert_eq!(buffer.text(), text);
            let next = apply_delete(&mut buffer, &cursor(1), &none).unwrap();
            assert_eq!((buffer.text().as_str(), next.primary.index), ("ab", 1));
        }
    }

    #[test]
    fn wordwise_deletion_removes_a_word_and_the_whitespace_toward_it() {
        type Delete = fn(&mut BufferState, &CursorRange, &egui::Modifiers) -> Option<CursorRange>;
        let wordwise = modifiers(|modifiers| modifiers.ctrl = true);
        for (delete, at, expected_text, expected_index) in [
            (apply_backspace as Delete, 11, "alpha  ", 7),
            (apply_delete as Delete, 0, "beta", 0),
        ] {
            let mut buffer = buffer("alpha  beta");
            let next = delete(&mut buffer, &cursor(at), &wordwise).unwrap();
            assert_eq!(buffer.text(), expected_text);
            assert_eq!(next.primary.index, expected_index);
        }
    }

    #[test]
    fn delete_selection_collapses_to_start_with_next_row_preference() {
        let mut buffer = buffer("alpha beta");

        let next = apply_delete_selection(&mut buffer, &selection(5, 10)).unwrap();

        assert_eq!(buffer.text(), "alpha");
        assert_eq!(next.primary.index, 5);
        assert!(next.primary.prefer_next_row);
    }

    #[test]
    fn cut_records_cut_source_and_returns_document_text() {
        let mut buffer = buffer("a\u{200e}\n\tb");

        let (next, cut) = apply_cut(&mut buffer, &selection(1, 4)).unwrap();

        assert_eq!(cut, "\u{200e}\n\t");
        assert_eq!(buffer.text(), "ab");
        assert_eq!(next.primary.index, 1);
        assert_eq!(
            buffer.document().history_entries().last().unwrap().source,
            PieceSource::Cut
        );
    }

    #[test]
    fn single_line_outdent_removes_at_most_one_indent_level() {
        // (text, cursor, indentation width, outdented text, cursor after)
        for (text, at, width, expected_text, expected_cursor) in [
            ("one\n\tword", 4, 4, "one\nword", 4),
            ("    indented", 6, 4, "indented", 2),
            ("    word", 6, 2, "  word", 4),
        ] {
            let mut buffer = buffer(text);
            let next = apply_outdent(&mut buffer, &cursor(at), width).unwrap();
            assert_eq!(buffer.text(), expected_text);
            assert_eq!(next, cursor(expected_cursor));
        }

        let mut buffer = buffer("plain");
        assert_eq!(apply_outdent(&mut buffer, &cursor(2), 4), None);
        assert_eq!(buffer.text(), "plain");
        assert_eq!(buffer.document().operation_undo_depth(), 1);
    }

    #[test]
    fn single_line_indent_inserts_a_tab_or_spaces_to_the_next_stop() {
        for (text, style, width, expected_text) in [
            ("ab", IndentationStyle::Spaces, 4, "ab  "),
            ("a", IndentationStyle::Spaces, 3, "a  "),
            ("ab", IndentationStyle::TabCharacter, 4, "ab\t"),
        ] {
            let mut buffer = buffer(text);
            let end = text.chars().count();
            let next = apply_indent(&mut buffer, &cursor(end), style, width).unwrap();
            assert_eq!(buffer.text(), expected_text);
            assert_eq!(next, cursor(expected_text.chars().count()));
        }
    }

    #[test]
    fn multiline_selection_indents_every_selected_line_as_one_undo_step() {
        let mut buffer = buffer("one\ntwo\nthree");
        let original_selection = selection(1, 7);

        let next = apply_indent(
            &mut buffer,
            &original_selection,
            IndentationStyle::TabCharacter,
            4,
        )
        .unwrap();

        assert_eq!(buffer.text(), "\tone\n\ttwo\nthree");
        assert_eq!(next, selection(2, 9));
        assert_eq!(buffer.document().operation_undo_depth(), 2);
        assert_eq!(buffer.undo_last_text_operation(), Some(original_selection));
        assert_eq!(buffer.text(), "one\ntwo\nthree");
    }

    #[test]
    fn multiline_outdent_handles_mixed_tabs_and_spaces() {
        let mut buffer = buffer("\tone\n    two\nthree");
        let selected = selection(1, 11);

        let next = apply_outdent(&mut buffer, &selected, 4).unwrap();

        assert_eq!(buffer.text(), "one\ntwo\nthree");
        assert_eq!(next, selection(0, 6));
        assert_eq!(buffer.document().operation_undo_depth(), 2);
        assert_eq!(buffer.undo_last_text_operation(), Some(selected));
        assert_eq!(buffer.text(), "\tone\n    two\nthree");
    }
}
