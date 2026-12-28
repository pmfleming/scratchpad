//! Markdown line classification and the per-document fence index.
//!
//! Everything here is pure over `&str` or over a [`DocumentSnapshot`] and has
//! no egui dependency. Nothing in this module runs unless Markdown is switched
//! on for a document; the call sites record the work through the Markdown
//! counters in `capacity_metrics`, the functions themselves do not.
//!
//! Scope: ATX headings, fenced code blocks and GitHub-style pipe tables at the
//! top level of the document. The block structure that decides where fenced
//! code is (block quotes, list items, HTML blocks, indented code) is tracked
//! line by line as CommonMark reads it; lines in containers, HTML blocks and
//! anything that cannot be proven are `Unknown` (plain text), and a lone
//! carriage return makes the rest unknown (the rules are in `fence_machine`).
//! Inline: code spans, emphasis and links, each on one line (`inline`).
//! Setext headings and other inline syntax are not recognised.
//!
//! [`DocumentSnapshot`]: crate::app::domain::DocumentSnapshot

mod cell_edit;
mod document_fences;
mod emphasis;
mod fence_edit;
mod fence_index;
mod fence_line;
mod fence_machine;
mod fence_scan;
mod inline;
mod line;
mod link;
mod list_line;
mod table;
mod table_commands;
mod table_locator;
mod table_make;
mod table_views;

#[cfg(test)]
pub(crate) use self::{
    document_fences::FenceCatchUp,
    fence_edit::EDIT_LINE_PROBE_CHARS,
    line::{fence_marker, line_class},
    table::ColumnAlignment,
    table_locator::{MAX_ROW_BYTES, MAX_TABLE_BYTES, MAX_TABLE_CELLS, MAX_TABLE_ROWS},
};
pub(crate) use cell_edit::{
    cell_content, cell_text, empty_row, empty_row_caret, keeps_cells, keeps_cells_by_ends,
    widen_over_escapes,
};
pub(crate) use document_fences::DocumentFences;
pub(crate) use emphasis::{
    AtCaret, Emphasis, InSelection, MarkerEdit, emphasis_at_caret, emphasis_in, is_in_code,
    touches_code, trimmed, word_around,
};
pub(crate) use fence_edit::{EditedSpan, FenceEdit};
pub(crate) use fence_index::{
    FenceEntry, FenceIndex, FenceIndexStatus, FenceLayoutKey, FenceState,
};
#[cfg(test)]
pub(crate) use fence_line::ALL_HTML_ENDS;
pub(crate) use fence_line::{FenceLineScanner, LineClass};
pub(crate) use fence_scan::{
    BATCH_MAX_ENTRIES, FENCE_SCAN_STEP_BYTES, FenceScanBatch, FenceScanJob, FenceScanStats,
    FenceScanStatus,
};
#[cfg(test)]
pub(crate) use inline::MAX_INLINE_MATCHES;
pub(crate) use inline::{InlineKind, InlineSpans, may_hold_spans};
pub(crate) use line::{FenceChar, FenceMarker, heading_level};
#[cfg(test)]
pub(crate) use link::links_in;
pub(crate) use link::{address, address_at, escaped_label, link_around, link_to, touches_link};
pub(crate) use list_line::{
    Continuation, columns, content_start, continuation, indentation, indentation_of, item_width,
    may_open_fence,
};
pub(crate) use table::{TableCell, table_delimiter, table_row};
pub use table_commands::{CellIndex, CommandTarget, TableCommand, TableCommandSet};
pub(crate) use table_locator::MAX_TABLE_COLUMNS;
pub(crate) use table_locator::{
    GridRow, GridTable, RowBlock, SliceLines, TABLE_REACH_LINES, within_caps,
};
pub(crate) use table_make::{MadeTable, MakeTable, PointedLines, make_table, plain_text};
pub(crate) use table_views::{SavedTables, TableView, TableViews};

/// The line's text without its line ending: a trailing `\n`, then a trailing
/// `\r`, are removed. Text after an earlier `\n` is ignored.
fn line_content(line: &str) -> &str {
    let line = line.split('\n').next().unwrap_or_default();
    line.strip_suffix('\r').unwrap_or(line)
}

#[cfg(test)]
mod tests;
