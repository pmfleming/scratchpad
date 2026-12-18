//! Edits inside one cell of a grid table, and the invariant they keep.
//!
//! The editor's table rules edit one cell at a time. Text written into a
//! cell has its line breaks turned into spaces and its pipes escaped
//! ([`cell_text`]); a deletion never takes one half of an escaped pipe
//! ([`widen_over_escapes`]). Whatever the rule, [`keeps_cells`] parses the row
//! as the edit would leave it, with the strict-row parser the table locator
//! uses, and accepts the edit only if the row keeps every cell boundary
//! (those after the edit moved by its length). An edit that fails is refused
//! before it is applied, never applied and repaired.
use super::table::TableCell;
use super::table_locator::GridRow;
use crate::app::capacity_metrics;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::ops::Range;

/// `text` as it is written into a cell: each line break (`\r\n`, `\r` or
/// `\n`) becomes one space, and each pipe not already escaped within `text`
/// is escaped. A typed pipe is therefore written `\|`.
#[must_use]
pub(crate) fn cell_text(text: &str) -> Cow<'_, str> {
    if !text
        .bytes()
        .any(|byte| matches!(byte, b'|' | b'\n' | b'\r'))
    {
        return Cow::Borrowed(text);
    }
    let mut written = String::with_capacity(text.len() + 8);
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                chars.next_if_eq(&'\n');
                written.push(' ');
            }
            '\n' => written.push(' '),
            '|' => {
                if !written.ends_with('\\') {
                    written.push('\\');
                }
                written.push('|');
            }
            _ => written.push(ch),
        }
    }
    Cow::Owned(written)
}

/// Line-local chars `range` of `line` (a row's text), grown so that it never
/// holds only one half of an escaped pipe: a backslash and the pipe after it
/// go together.
#[must_use]
pub(crate) fn widen_over_escapes(line: &str, range: Range<usize>) -> Range<usize> {
    if range.is_empty() {
        return range;
    }
    let chars: Vec<char> = line.chars().collect();
    let escape_at =
        |index: usize| index + 1 < chars.len() && chars[index] == '\\' && chars[index + 1] == '|';
    let start = if range.start > 0 && escape_at(range.start - 1) {
        range.start - 1
    } else {
        range.start
    };
    let end = if escape_at(range.end - 1) {
        range.end + 1
    } else {
        range.end
    };
    start..end.min(chars.len())
}

/// Whether replacing line-local chars `range` of `row` with `text` keeps the
/// row's cells: the same number of cells, every boundary where it was, and
/// those after the edit moved by its length. `range` must lie inside cell
/// `column` (between its pipes) and `text` must not hold a line break.
#[must_use]
pub(crate) fn keeps_cells(row: &GridRow, column: usize, range: Range<usize>, text: &str) -> bool {
    let Some(cell) = row.cells().get(column) else {
        return false;
    };
    if range.start > range.end
        || range.start < cell.chars.start
        || range.end > cell.chars.end
        || text.contains(['\n', '\r'])
    {
        return false;
    }
    let line = row.text();
    let (Some(from), Some(to)) = (byte_offset(line, range.start), byte_offset(line, range.end))
    else {
        return false;
    };
    let mut edited = String::with_capacity(line.len() + text.len());
    edited.push_str(&line[..from]);
    edited.push_str(text);
    edited.push_str(&line[to..]);
    capacity_metrics::record_markdown_parse_lines(1);
    let Some(parsed) = GridRow::parse(&edited) else {
        return false;
    };
    let shift = Shift {
        chars: text.chars().count() as isize - range.len() as isize,
        bytes: text.len() as isize - (to - from) as isize,
    };
    parsed.cells().len() == row.cells().len()
        && row
            .cells()
            .iter()
            .zip(parsed.cells())
            .enumerate()
            .all(|(index, (old, new))| cell_kept(index.cmp(&column), old, new, &shift))
}

/// Whether cell `old` became `new` as it must, lying before (`Less`), at or
/// after the edited cell: unchanged, its end moved by `shift`, or moved whole.
fn cell_kept(place: Ordering, old: &TableCell, new: &TableCell, shift: &Shift) -> bool {
    match place {
        Ordering::Less => old == new,
        Ordering::Equal => {
            new.chars.start == old.chars.start
                && new.bytes.start == old.bytes.start
                && moved(old.chars.end, new.chars.end, shift.chars)
                && moved(old.bytes.end, new.bytes.end, shift.bytes)
        }
        Ordering::Greater => {
            moved(old.chars.start, new.chars.start, shift.chars)
                && moved(old.chars.end, new.chars.end, shift.chars)
                && moved(old.bytes.start, new.bytes.start, shift.bytes)
                && moved(old.bytes.end, new.bytes.end, shift.bytes)
        }
    }
}

/// Whether inserting `text`, already passed through [`cell_text`], in place
/// of line-local chars `range` of `row` keeps the row's cells, decided
/// without parsing the edited row (for text too large to scan on the UI
/// thread). `range` must already be widened over escapes. Such text holds no
/// line break and no unescaped pipe, so the only boundary it can move is the
/// pipe right after `range`: it must stay escaped, or unescaped, as it was.
#[must_use]
pub(crate) fn keeps_cells_by_ends(
    row: &GridRow,
    column: usize,
    range: Range<usize>,
    last_char: Option<char>,
) -> bool {
    let Some(cell) = row.cells().get(column) else {
        return false;
    };
    if range.start > range.end || range.start < cell.chars.start || range.end > cell.chars.end {
        return false;
    }
    let chars: Vec<char> = row.text().chars().collect();
    if chars.get(range.end) != Some(&'|') {
        return true;
    }
    let escaped_before = range.end > 0 && chars[range.end - 1] == '\\';
    let before_after = last_char.or_else(|| range.start.checked_sub(1).map(|index| chars[index]));
    escaped_before == (before_after == Some('\\'))
}

/// The cell's text without its padding: line-local chars from its first to
/// just after its last char that is not a space or tab. A blank cell gives an
/// empty range one char in (after one padding space), or at its start when
/// it is empty.
#[must_use]
pub(crate) fn cell_content(row: &GridRow, column: usize) -> Option<Range<usize>> {
    let cell = row.cells().get(column)?;
    let text = row.cell_text(column)?;
    let blank = |ch: char| ch == ' ' || ch == '\t';
    let trimmed = text.trim_matches(blank);
    if trimmed.is_empty() {
        let point = cell.chars.start + usize::from(!cell.chars.is_empty());
        return Some(point..point);
    }
    // Spaces and tabs are one byte and one char each.
    let leading = text.len() - text.trim_start_matches(blank).len();
    let trailing = text.len() - text.trim_end_matches(blank).len();
    Some(cell.chars.start + leading..cell.chars.end - trailing)
}

/// A new body row of `columns` empty cells, each two spaces wide, so the
/// caret can sit between its padding spaces.
#[must_use]
pub(crate) fn empty_row(columns: usize) -> String {
    let mut row = String::with_capacity(empty_row_len(columns));
    row.push('|');
    for _ in 0..columns {
        row.push_str("  |");
    }
    row
}

/// Bytes (and chars) of [`empty_row`]`(columns)`.
#[must_use]
pub(crate) fn empty_row_len(columns: usize) -> usize {
    1 + columns * 3
}

/// The line-local char where an empty cell of [`empty_row`] puts the caret.
#[must_use]
pub(crate) fn empty_row_caret(column: usize) -> usize {
    2 + column * 3
}

struct Shift {
    chars: isize,
    bytes: isize,
}

fn byte_offset(line: &str, chars: usize) -> Option<usize> {
    if chars == 0 {
        return Some(0);
    }
    line.char_indices()
        .map(|(byte, _)| byte)
        .chain(std::iter::once(line.len()))
        .nth(chars)
}

fn moved(old: usize, new: usize, by: isize) -> bool {
    old.checked_add_signed(by) == Some(new)
}
