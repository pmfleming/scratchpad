//! Cells of a grid table as the editor's table rules see them.
use super::table_locator::GridRow;
use std::ops::Range;

/// The cell's text without its padding: line-local chars from its first to
/// just after its last char that is not a space or tab. A blank cell gives an
/// empty range one char in (after one padding space), or at its start when
/// it is empty.
#[must_use]
pub fn cell_content(row: &GridRow, column: usize) -> Option<Range<usize>> {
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
