//! Markdown line classification and the per-document fence index.
//!
//! Everything here is pure over `&str` or over a [`DocumentSnapshot`] and has
//! no egui dependency. Nothing in this module runs unless Markdown is switched
//! on for a document; the call sites record the work through the Markdown
//! counters in `capacity_metrics`, the functions themselves do not.
//!
//! Scope: ATX headings, fenced code blocks and GitHub-style pipe tables at the
//! top level of the document. Container blocks (block quotes, list items) and
//! HTML blocks are not parsed; where they could decide which lines are fenced
//! code, the fence state is `Unknown` (plain text) until it can be proven
//! again, and a lone carriage return makes the rest unknown (the rules are in
//! `fence_machine`). Setext headings and inline syntax are not recognised.
//!
//! [`DocumentSnapshot`]: crate::app::domain::DocumentSnapshot

mod cell_edit;
mod document_fences;
mod fence_edit;
mod fence_index;
mod fence_line;
mod fence_machine;
mod fence_scan;
mod line;
mod table;
mod table_commands;
mod table_locator;

pub use cell_edit::{
    cell_content, cell_text, empty_row, empty_row_caret, empty_row_len, keeps_cells,
    keeps_cells_by_ends, widen_over_escapes,
};
pub use document_fences::{DocumentFences, FenceCatchUp};
pub use fence_edit::{EDIT_INSERTED_BYTES, EDIT_LINE_PROBE_CHARS, EditedSpan, FenceEdit};
pub use fence_index::{FenceEntry, FenceIndex, FenceIndexStatus, FenceLayoutKey, FenceState};
pub(crate) use fence_line::FenceLineScanner;
pub use fence_line::LineClass;
pub(crate) use fence_scan::BATCH_MAX_ENTRIES;
pub use fence_scan::{
    FENCE_SCAN_PUBLISH_INTERVAL, FENCE_SCAN_STEP_BYTES, FenceScanBatch, FenceScanJob,
    FenceScanStats, FenceScanStatus, FenceScanStep,
};
#[cfg(test)]
pub(crate) use line::line_class;
pub use line::{FenceChar, FenceMarker, fence_marker, heading_level};
pub use table::{ColumnAlignment, TableCell, TableDelimiter, TableRow, table_delimiter, table_row};
pub use table_commands::{
    CellIndex, CommandTarget, TableCommand, TableCommandEdit, TableCommandSet,
};
pub use table_locator::{
    GridRow, GridTable, MAX_TABLE_BYTES, MAX_TABLE_CELLS, MAX_TABLE_COLUMNS, MAX_TABLE_ROWS,
    SliceLines, TableLocator,
};

/// The line's text without its line ending: a trailing `\n`, then a trailing
/// `\r`, are removed. Text after an earlier `\n` is ignored.
fn line_content(line: &str) -> &str {
    let line = line.split('\n').next().unwrap_or_default();
    line.strip_suffix('\r').unwrap_or(line)
}

#[cfg(test)]
mod tests;
