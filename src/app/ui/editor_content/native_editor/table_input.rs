//! Keyboard rules inside grid tables (Markdown on).
//!
//! A grid hides its pipes and delimiter row, so plain-text editing inside it
//! could delete a separator the user cannot see. Table rules are dispatched
//! before ordinary movement and editing, with the key in hand, and apply only
//! to a caret, or a selection inside one cell, in a table that this frame's
//! layout drew as a grid and that the table locator proves for the current
//! text (the locator is caught up with every edit before it is asked, so
//! several events in one frame each see the text the previous one left).
//! Everything else falls through to the plain rules untouched.
//!
//! The details the rules leave open:
//!
//! - The source is shown as written, padding included, so every position
//!   between a cell's pipes is a caret stop. Left and Right step through
//!   them and, at a cell's edge, into the neighbouring cell's edge in reading
//!   order (skipping the delimiter row); at the table's first or last cell
//!   they leave the table as plain movement would from the row's edge (at
//!   the document's edge they stay). Word movement and word deletion stop at
//!   the cell's edges.
//! - Home and End go to the start and end of the cell's content (its text
//!   without padding). Ctrl+Home, Ctrl+End, Page Up and Page Down are plain.
//! - Up and Down keep the caret's offset from the cell's start, at most the
//!   end of the target cell's content. Past the header or the last row they
//!   are plain movement, which leaves the table; at the document's edge they
//!   stay, as plain movement does on the first and last line.
//! - Tab and Shift+Tab select the content of the next or previous cell; a
//!   blank cell gets a caret after its first padding space. Shift+Tab in the
//!   first cell selects that cell's content. Enter puts the caret at the end
//!   of the content of the cell below. Past the table's last cell, Tab and
//!   Enter are plain for now, and so is all editing.
//! - A caret placed by anything but a key or a click (undo, redo, find,
//!   go-to) before the opening pipe, after the closing pipe or in the
//!   delimiter row moves into the nearest cell (the delimiter row's caret to
//!   the header row) when the next table rule acts, with no undo entry.
//! - Several events in one frame: moving keeps the frame's drawn grid
//!   valid, but any edit (plain typing outside the table, undo) makes it stale,
//!   and the rest of the frame's input then waits for the next frame
//!   whenever the caret is in a pipe table ([`TableInput::must_defer`]).
mod navigation;
mod rows;

use super::CursorRange;
use crate::app::domain::markdown::{DocumentFences, GridRow, GridTable};
use crate::app::domain::{BufferState, CharCursor, EditorViewState, PartedLayout};
use std::cell::RefCell;
use std::ops::Range;
use std::sync::Arc;

/// What table rules need from one editor frame: the document's fences (its
/// table locator) and the tables the frame's layout drew as grids.
#[derive(Clone, Copy)]
pub(super) struct TableContext<'a> {
    pub(super) fences: &'a RefCell<DocumentFences>,
    pub(super) drawn: &'a PartedLayout,
}

/// What a table rule is asked to do.
#[derive(Clone, Copy, Debug)]
pub(super) enum TableAction {
    Move(Motion),
    /// Tab, or Shift+Tab with `backward`.
    NextCell {
        backward: bool,
    },
    /// Enter.
    CellBelow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Motion {
    Left { word: bool },
    Right { word: bool },
    Up,
    Down,
    Home,
    End,
}

/// What became of an input event under table rules.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum TableOutcome {
    /// Not a table rule: the plain handling applies.
    Plain,
    /// The caret leaves the table: plain movement for the same key, from
    /// this caret.
    PlainFrom(CursorRange),
    /// Handled; whether the document changed.
    Done { changed: bool },
}

/// Table rules for one view over one input pass.
pub(super) struct TableInput<'a> {
    fences: &'a mut DocumentFences,
    /// The tables this view's layout drew as grids.
    drawn: &'a PartedLayout,
    /// The revision the drawn layout describes. Any edit makes it stale.
    accepted_revision: u64,
}

/// A caret, or a selection inside one cell, in a cell of a drawn grid.
struct CellCaret {
    table: Arc<GridTable>,
    /// Index of the caret's row among the table's rows.
    row: usize,
    column: usize,
    /// Document char where the row's line starts.
    line_start: usize,
    /// The view's selection, as line-local chars (empty for a caret).
    selection: Range<usize>,
    /// The line-local char of the selection's primary end.
    caret: usize,
}

impl CellCaret {
    fn grid_row(&self) -> &GridRow {
        &self.table.rows()[self.row]
    }

    fn cell(&self) -> Range<usize> {
        self.grid_row().cells()[self.column].chars.clone()
    }

    /// The document char of line-local char `local` of the caret's row.
    fn at(&self, local: usize) -> usize {
        self.line_start + local
    }
}

impl<'a> TableInput<'a> {
    pub(super) fn new(
        fences: &'a mut DocumentFences,
        drawn: &'a PartedLayout,
        revision: u64,
    ) -> Self {
        Self {
            fences,
            drawn,
            accepted_revision: revision,
        }
    }

    /// Whether the rest of this pass's events must wait for the next frame:
    /// an edit changed the text since the grid was
    /// laid out, and the caret is in a pipe table the locator proves. The
    /// next frame lays it out again first, so no rule acts on a stale grid.
    pub(super) fn must_defer(&mut self, buffer: &mut BufferState, view: &EditorViewState) -> bool {
        if buffer.document_revision() == self.accepted_revision {
            return false;
        }
        let Some(cursor) = view.cursor_range else {
            return false;
        };
        self.fences.catch_up(buffer.document_mut());
        let tree = buffer.document().piece_tree();
        tree.try_line_index_at_offset(cursor.primary.index)
            .ok()
            .and_then(|line| self.fences.table_at_line(tree, line))
            .is_some()
    }

    /// Applies `action` if table rules govern the view's caret.
    pub(super) fn apply(
        &mut self,
        action: TableAction,
        buffer: &mut BufferState,
        view: &mut EditorViewState,
    ) -> TableOutcome {
        let Some(caret) = self.locate(buffer, view) else {
            return TableOutcome::Plain;
        };
        let outcome = match action {
            TableAction::Move(motion) => {
                let step = navigation::motion(&caret, motion, buffer.document().piece_tree());
                navigation::take_step(step, buffer, view)
            }
            TableAction::NextCell { backward } => rows::next_cell(&caret, backward, buffer, view),
            TableAction::CellBelow => rows::cell_below(&caret, buffer, view),
        };
        self.accepted_revision = buffer.document_revision();
        outcome
    }

    /// The view's caret in a cell of a drawn grid, normalised into a cell if
    /// it is collapsed outside one (see the module documentation).
    fn locate(
        &mut self,
        buffer: &mut BufferState,
        view: &mut EditorViewState,
    ) -> Option<CellCaret> {
        if buffer.document_revision() != self.accepted_revision {
            return None;
        }
        let cursor = view.cursor_range?;
        self.fences.catch_up(buffer.document_mut());
        let tree = buffer.document().piece_tree();
        let line = tree.try_line_index_at_offset(cursor.primary.index).ok()?;
        let table = self.fences.table_at_line(tree, line)?;
        let drawn = self
            .drawn
            .tables
            .iter()
            .any(|geometry| geometry.first_line == table.first_line());
        if !drawn {
            return None;
        }
        let line_start = tree.line_info(line).start_char;
        let row = line - table.first_line();
        let local = cursor.primary.index.checked_sub(line_start)?;
        if cursor.is_empty() {
            let (row, caret) = normalized(&table, row, local)?;
            let line_start = tree.line_info(table.first_line() + row).start_char;
            if line_start + caret != cursor.primary.index {
                let normalized = CursorRange::one(CharCursor::new(line_start + caret));
                view.set_cursor_range_anchored(buffer, normalized);
            }
            return Some(CellCaret::collapsed(table, row, line_start, caret));
        }
        let other = cursor.secondary.index.checked_sub(line_start)?;
        let grid_row = table.rows().get(row)?;
        let column = grid_row.cell_at_char(local)?;
        if row == 1 || grid_row.cell_at_char(other) != Some(column) {
            return None; // a selection across cells is plain text
        }
        Some(CellCaret {
            table,
            row,
            column,
            line_start,
            selection: local.min(other)..local.max(other),
            caret: local,
        })
    }
}

impl CellCaret {
    fn collapsed(table: Arc<GridTable>, row: usize, line_start: usize, caret: usize) -> Self {
        let column = table.rows()[row].cell_at_char(caret).unwrap_or_default();
        Self {
            table,
            row,
            column,
            line_start,
            selection: caret..caret,
            caret,
        }
    }
}

/// The row and line-local char of the cell position nearest line-local
/// char `local` of row `row`: before the opening pipe goes to the first
/// cell's start, after the closing pipe to the last cell's end, and the
/// delimiter row to the same place in the header row.
fn normalized(table: &GridTable, row: usize, local: usize) -> Option<(usize, usize)> {
    let cells = table.rows().get(row)?.cells();
    let last = cells.len().checked_sub(1)?;
    let column = table.rows()[row]
        .cell_at_char(local)
        .unwrap_or(if local == 0 { 0 } else { last });
    let offset = local.saturating_sub(cells[column].chars.start);
    let target_row = if row == 1 { 0 } else { row };
    let target = &table.rows()[target_row].cells().get(column)?.chars;
    Some((target_row, target.start + offset.min(target.len())))
}
