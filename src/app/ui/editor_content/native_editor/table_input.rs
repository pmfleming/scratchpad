//! Keyboard and editing rules inside grid tables (Markdown on).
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
//!   order (skipping the delimiter row); at the table's first cell Left goes
//!   to the end of the line above the table (before its line ending), at
//!   its last cell Right to the start of the line below it (at the
//!   document's edge they stay). Word movement and word deletion stop at
//!   the cell's edges.
//! - Home and End go to the start and end of the cell's content (its text
//!   without padding). Ctrl+Home, Ctrl+End, Page Up and Page Down are plain.
//! - Up and Down keep the caret's offset from the cell's start, at most the
//!   end of the target cell's content. Past the header or the last row they
//!   leave the table to the line above or below it (below the delimiter
//!   row of a header-only table), keeping the caret's offset from the row's
//!   start, at most the end of that line's content; at the document's edge
//!   they stay, as plain movement does on the first and last line.
//!   Where a cell on the way has several rows they go by rows instead: to
//!   the next row of the cell, then to the nearest row of the cell above or
//!   below, keeping the caret's x.
//! - Tab and Shift+Tab select the content of the next or previous cell; a
//!   blank cell gets a caret after its first padding space. Shift+Tab in the
//!   first cell selects that cell's content. Enter puts the caret at the end
//!   of the content of the cell below.
//! - A new row (Tab in the last cell, Enter on the last row) has the table's
//!   cell count, each cell two spaces, and the line ending of the row it
//!   follows; it is one undo step. If the row would take the table over a
//!   cap, the caret leaves the table to the line below instead (a line break
//!   is added after the table when it ends the document).
//! - A caret placed by anything but a key or a click (undo, redo, find,
//!   go-to) before the opening pipe, after the closing pipe or in the
//!   delimiter row moves into the nearest cell (the delimiter row's caret to
//!   the header row) when the next table rule acts, with no undo entry.
//! - Typed and pasted text is written with `cell_text`; deletions take an
//!   escaped pipe whole. Every edit is checked with `keeps_cells` first and
//!   refused, with no undo entry, if the row would change its cells (a
//!   backslash typed before a pipe, text between the two halves of an
//!   escaped pipe). Text too large for the UI thread is converted on the
//!   preparation worker and checked by its ends.
//! - Several events in one frame: the edits these rules make inside a row
//!   keep the frame's drawn grids valid, but any other edit (a new row, which
//!   moves the tables below it; plain typing outside the table; undo) makes
//!   them stale, and the rest of the frame's input then waits for the next
//!   frame whenever the caret is in a pipe table or on a drawn grid's line
//!   ([`TableInput::must_defer`]).
mod commands;
mod edit;
mod joined;
mod make;
pub(super) use edit::CellText;
mod navigation;
mod rows;

pub(crate) use commands::{apply_table_command, shown_table_at_caret, table_commands_at_caret};
pub(crate) use make::{can_make_table, make_plain_text_at_caret, make_table_at_caret};

use super::CursorRange;
use super::tall_lines::TallGalley;
use crate::app::domain::markdown::{DocumentFences, GridRow, GridTable};
use crate::app::domain::{BufferState, CharCursor, EditorViewState, PartedLayout, PieceSource};
use navigation::try_line_start;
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

/// An edit the editor's context menu makes to a view's selection.
#[derive(Clone, Copy, Debug)]
pub(crate) enum MenuTableEdit<'t> {
    Cut,
    Delete,
    /// Inserted text (a Unicode control character).
    Insert(&'t str),
}

/// What table rules made of a [`MenuTableEdit`].
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MenuTableOutcome {
    /// Not inside a grid cell: the menu's plain edit applies.
    Plain,
    /// It would have changed a row's cells: nothing was changed.
    Refused,
    /// Applied, with the view's caret moved; a cut's text for the clipboard.
    Applied { cut: Option<String> },
}

/// Applies `edit` under table rules when the view's selection lies inside
/// one cell of a grid the view drew for the current text. A stale drawing
/// (the text changed since) refuses edits inside a pipe table rather than
/// guess.
pub(crate) fn table_edit_from_menu(
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    fences: &mut DocumentFences,
    edit: MenuTableEdit<'_>,
) -> MenuTableOutcome {
    let collapsed = view.cursor_range.is_none_or(|cursor| cursor.is_empty());
    let Some((revision, parts)) = view.drawn_grids.clone() else {
        return MenuTableOutcome::Plain;
    };
    let action = match edit {
        MenuTableEdit::Cut | MenuTableEdit::Delete if collapsed => {
            return MenuTableOutcome::Plain;
        }
        MenuTableEdit::Cut => TableAction::Cut,
        MenuTableEdit::Delete => TableAction::Delete {
            forward: true,
            word: false,
        },
        MenuTableEdit::Insert(text) => TableAction::Insert {
            text: CellText::Borrowed(text),
            source: PieceSource::Edit,
        },
    };
    let mut input = TableInput::new(fences, &parts, revision);
    if input.must_defer(buffer, view) {
        return MenuTableOutcome::Refused;
    }
    match input.apply(action, buffer, view) {
        TableOutcome::Plain => MenuTableOutcome::Plain,
        TableOutcome::Done { changed: false } | TableOutcome::Unavailable => {
            MenuTableOutcome::Refused
        }
        TableOutcome::Done { changed: true } => MenuTableOutcome::Applied { cut: None },
        TableOutcome::Cut(text) => MenuTableOutcome::Applied { cut: Some(text) },
    }
}

/// What a table rule is asked to do.
#[derive(Debug)]
pub(super) enum TableAction<'t> {
    /// Typed, committed or pasted text.
    Insert {
        text: CellText<'t>,
        source: PieceSource,
    },
    Cut,
    Move(Motion),
    /// Tab, or Shift+Tab with `backward`.
    NextCell {
        backward: bool,
    },
    /// Enter.
    CellBelow,
    /// Backspace, or Delete with `forward`; Ctrl or Alt for `word`.
    Delete {
        forward: bool,
        word: bool,
    },
    /// A key that edits plain text but has no table rule (Tab with Alt,
    /// Ctrl or Command): inside a cell it does nothing.
    Inert,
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
    /// Handled; whether the document changed (a refused edit did not).
    Done { changed: bool },
    /// Cut: the document changed and this text goes to the clipboard.
    Cut(String),
    /// The caret is in a drawn grid, but what the rule needs cannot be read
    /// or proven now: nothing was changed, and the event must not reach the
    /// plain rules either.
    Unavailable,
}

/// Where [`TableInput::locate`] found the view's caret.
enum Located {
    Cell(CellCaret),
    /// Not in a drawn grid: the plain rules apply.
    Plain,
    /// Text needed to place it could not be read: no rule may act.
    Unavailable,
}

/// Table rules for one view over one input pass.
pub(super) struct TableInput<'a> {
    fences: &'a mut DocumentFences,
    /// The tables this view's layout drew as grids.
    drawn: &'a PartedLayout,
    /// The revision the drawn layout describes, moved on by the edits table
    /// rules make that keep the line count (they move no table). Any other
    /// edit makes the drawn layout stale.
    accepted_revision: u64,
    /// The rows of the drawn tables, when some lines have several.
    rows: Option<DrawnRows<'a>>,
}

/// The rows of a galley with table lines of several, as laid out.
pub(super) struct DrawnRows<'a> {
    tall: TallGalley<'a>,
    char_offset_base: usize,
    /// The text they show.
    revision: u64,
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
    cursor: CursorRange,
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
            rows: None,
        }
    }

    /// These rules, moving up and down by the rows of `tall`, whose first
    /// char is document char `char_offset_base`.
    pub(super) fn with_rows(
        mut self,
        tall: Option<TallGalley<'a>>,
        char_offset_base: usize,
    ) -> Self {
        self.rows = tall.map(|tall| DrawnRows {
            tall,
            char_offset_base,
            revision: self.accepted_revision,
        });
        self
    }

    /// Whether the rest of this pass's events must wait for the next frame:
    /// an edit table rules did not make changed the text since the grid was
    /// laid out, and the caret is in a pipe table the locator proves, or on
    /// a line the layout drew as a grid. The next frame lays it out again
    /// first, so no rule acts on a stale grid.
    pub(super) fn must_defer(&mut self, buffer: &mut BufferState, view: &EditorViewState) -> bool {
        if buffer.document_revision() == self.accepted_revision {
            return false;
        }
        let Some(cursor) = view.cursor_range else {
            return false;
        };
        self.fences.catch_up(buffer.document_mut());
        let tree = buffer.document().piece_tree();
        let Ok(line) = tree.try_line_index_at_offset(cursor.primary.index) else {
            return false;
        };
        self.drawn_at(line).is_some() || self.fences.table_at_line(tree, line).is_some()
    }

    /// The header line of the drawn grid that covers document line `line`.
    fn drawn_at(&self, line: usize) -> Option<usize> {
        self.drawn
            .tables
            .iter()
            .find(|geometry| {
                (geometry.first_line..geometry.first_line + geometry.table_rows).contains(&line)
            })
            .map(|geometry| geometry.first_line)
    }

    /// Applies `action` if table rules govern the view's caret.
    pub(super) fn apply(
        &mut self,
        action: TableAction<'_>,
        buffer: &mut BufferState,
        view: &mut EditorViewState,
    ) -> TableOutcome {
        let caret = match self.locate(buffer, view) {
            Located::Cell(caret) => caret,
            Located::Plain => return TableOutcome::Plain,
            Located::Unavailable => {
                // The drawing cannot be trusted: lay the slice out again.
                view.layout_cache.clear();
                view.drawn_grids = None;
                return TableOutcome::Unavailable;
            }
        };
        let lines_before = buffer.document().piece_tree().metrics().newlines;
        let outcome = match action {
            TableAction::Insert { text, source } => {
                edit::insert(&caret, text, source, buffer, view)
            }
            TableAction::Cut => edit::cut(&caret, buffer, view),
            TableAction::Delete { forward, word } => {
                edit::delete(&caret, forward, word, buffer, view)
            }
            TableAction::Move(motion) => {
                let tree = buffer.document().piece_tree();
                let goal = view.cursor_horizontal_goal();
                let revision = buffer.document_revision();
                let rows = self.rows.as_ref().filter(|rows| rows.revision == revision);
                let moved =
                    rows.and_then(|rows| navigation::by_rows(&caret, motion, rows, goal, tree));
                if let Some((cursor, x)) = moved {
                    view.set_cursor_range_anchored_with_horizontal_goal(buffer, cursor, Some(x));
                    TableOutcome::Done { changed: false }
                } else {
                    let step = navigation::motion(&caret, motion, tree);
                    navigation::take_step(step, buffer, view)
                }
            }
            TableAction::NextCell { backward } => rows::next_cell(&caret, backward, buffer, view),
            TableAction::CellBelow => rows::cell_below(&caret, buffer, view),
            TableAction::Inert => TableOutcome::Done { changed: false },
        };
        // An edit inside one row leaves every drawn table where it was drawn;
        // one that adds a line (a new row, a line below the table) moves the
        // tables below it, so the rest of the pass waits for a new layout.
        if buffer.document().piece_tree().metrics().newlines == lines_before {
            self.accepted_revision = buffer.document_revision();
        }
        outcome
    }

    /// The view's caret in a cell of a drawn grid, normalised into a cell if
    /// it is collapsed outside one (see the module documentation).
    fn locate(&mut self, buffer: &mut BufferState, view: &mut EditorViewState) -> Located {
        let Some(cursor) = view.cursor_range else {
            return Located::Plain;
        };
        if buffer.document_revision() != self.accepted_revision {
            return Located::Plain;
        }
        self.fences.catch_up(buffer.document_mut());
        let tree = buffer.document().piece_tree();
        let Ok(line) = tree.try_line_index_at_offset(cursor.primary.index) else {
            return Located::Unavailable;
        };
        let drawn = self.drawn_at(line);
        let table = match self.fences.table_at_line(tree, line) {
            Some(table) if drawn == Some(table.first_line()) => table,
            // Drawn as a grid, but not proven now (the locator evicted the
            // table and cannot read it again): never plain text.
            _ if drawn.is_some() => return Located::Unavailable,
            _ => return Located::Plain,
        };
        let Some(line_start) = try_line_start(tree, line) else {
            return Located::Unavailable;
        };
        let found = Found {
            row: line - table.first_line(),
            table,
            line_start,
            cursor,
        };
        if cursor.is_empty() {
            found.collapsed(buffer, view)
        } else {
            found.selection()
        }
    }
}

/// The drawn grid table holding the view's caret, and where its row starts.
struct Found {
    table: Arc<GridTable>,
    row: usize,
    line_start: usize,
    cursor: CursorRange,
}

impl Found {
    /// A collapsed caret, normalised into the nearest cell.
    fn collapsed(self, buffer: &mut BufferState, view: &mut EditorViewState) -> Located {
        let Some(local) = self.cursor.primary.index.checked_sub(self.line_start) else {
            return Located::Plain;
        };
        let Some((row, caret)) = normalized(&self.table, self.row, local) else {
            return Located::Plain;
        };
        let tree = buffer.document().piece_tree();
        let line_start = if row == self.row {
            self.line_start
        } else {
            match try_line_start(tree, self.table.first_line() + row) {
                Some(start) => start,
                None => return Located::Unavailable,
            }
        };
        let mut cursor = self.cursor;
        if line_start + caret != cursor.primary.index {
            cursor = CursorRange::one(CharCursor::new(line_start + caret));
            view.set_cursor_range_anchored(buffer, cursor);
        }
        Located::Cell(CellCaret::collapsed(
            self.table, row, line_start, caret, cursor,
        ))
    }

    /// A selection inside one cell; one across cells is plain text.
    fn selection(self) -> Located {
        let local = self.cursor.primary.index.checked_sub(self.line_start);
        let other = self.cursor.secondary.index.checked_sub(self.line_start);
        let (Some(local), Some(other)) = (local, other) else {
            return Located::Plain;
        };
        let Some(grid_row) = self.table.rows().get(self.row) else {
            return Located::Plain;
        };
        let Some(column) = grid_row.cell_at_char(local) else {
            return Located::Plain;
        };
        if self.row == 1 || grid_row.cell_at_char(other) != Some(column) {
            return Located::Plain;
        }
        Located::Cell(CellCaret {
            column,
            table: self.table,
            row: self.row,
            line_start: self.line_start,
            selection: local.min(other)..local.max(other),
            caret: local,
            cursor: self.cursor,
        })
    }
}

impl CellCaret {
    fn collapsed(
        table: Arc<GridTable>,
        row: usize,
        line_start: usize,
        caret: usize,
        cursor: CursorRange,
    ) -> Self {
        let column = table.rows()[row].cell_at_char(caret).unwrap_or_default();
        Self {
            table,
            row,
            column,
            line_start,
            selection: caret..caret,
            caret,
            cursor,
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
