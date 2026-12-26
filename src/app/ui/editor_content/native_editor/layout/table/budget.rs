//! The frame's budget for grid-table work that no cache covers.
//!
//! A table's first layout (measuring every cell's width, shaping its rows)
//! is the costly one; the caps size one table at the caps to fit a frame,
//! but a slice can hold several. So the cold work of each frame is counted
//! in cells, deterministically: every width a table still needs measured,
//! plus every cell of each of its rows in the slice that the view did not
//! draw as a grid row of the same text in its last layout (egui keeps a
//! laid-out row only while it is drawn every frame). A table whose widths
//! are all cached is always laid out, its rows charged to the budget. A
//! table with widths to measure is laid out only if it fits what is left of
//! [`COLD_CELLS_PER_FRAME`], or if it is the frame's first such table and
//! little else was spent ([`FORCED_ALLOWANCE`]), so every frame makes
//! progress, even while scrolling. Otherwise it is drawn as plain source
//! this frame (unwrapped, one display row per line, as its grid will be,
//! so nothing around it moves) and becomes a grid on a following frame.
//! Tables nearest the line the user is looking at go first.
//!
//! A large table's columns are estimated before any of that (see
//! `estimate`), every cell once: only until a frame has estimated
//! [`ESTIMATED_CELLS_PER_FRAME`] cells does it start on another such table.
//!
//! The budget is per frame, not per layout: the layout after input and
//! every view drawn in the frame share it.
use super::measure::{ColumnLayout, text_key};
use super::slice_rows;
use crate::app::domain::PartedLayout;
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::domain::markdown::GridTable;
use eframe::egui;
use std::ops::Range;
use std::sync::Arc;

/// Cold cells one frame may lay out: one table at the caps in full view
/// (320 widths and 320 cells shaped), about 4 ms of layout on the
/// reference machine, so the frame stays near 6 ms at worst.
pub(in crate::app::ui::editor_content::native_editor) const COLD_CELLS_PER_FRAME: usize = 640;
/// What else a frame may have spent and still lay out its first table with
/// widths to measure whatever its size: ten rows of eight cells, more than
/// a wheel step brings into the slice.
pub(in crate::app::ui::editor_content::native_editor) const FORCED_ALLOWANCE: usize = 80;

/// Cells whose glyph advances a frame adds up before it leaves further
/// tables that need it to a later one: twenty blocks of rows, more than an
/// edit changes.
const ESTIMATED_CELLS_PER_FRAME: usize = 5_000;

/// Where the user is looking, to order the tables by.
#[derive(Clone, Debug)]
pub(in crate::app::ui::editor_content::native_editor) struct Focus {
    /// Document lines of the viewport.
    pub(in crate::app::ui::editor_content::native_editor) visible: Range<usize>,
    /// Document char of the caret, if any.
    pub(in crate::app::ui::editor_content::native_editor) caret: Option<usize>,
}

impl Focus {
    /// The caret's line when it is in view, else the viewport's middle line.
    fn line(&self, tree: &PieceTreeLite) -> usize {
        self.caret
            .and_then(|caret| tree.shown_line_index(caret))
            .filter(|line| self.visible.contains(line))
            .unwrap_or(self.visible.start + self.visible.len() / 2)
    }
}

/// What the slice's tables are laid out with.
pub(super) struct Plan<'a> {
    pub(super) tables: &'a [Arc<GridTable>],
    pub(super) first_line: usize,
    pub(super) line_count: usize,
    pub(super) focus: &'a Focus,
    pub(super) tree: &'a PieceTreeLite,
    /// The view's last layout, whose grid rows egui still holds.
    pub(super) drawn: Option<&'a PartedLayout>,
}

/// The outcome of [`plan`].
pub(super) struct Planned {
    /// The column layout of each table, in document order; `None` for a
    /// table left as plain source this frame.
    pub(super) columns: Vec<Option<ColumnLayout>>,
    /// The keys of the grid rows laid out, sorted (see [`text_key`]). A
    /// change of column width also re-shapes a row; that is the bounded cost
    /// of an edit, not of a first layout.
    pub(super) row_keys: Vec<u64>,
}

/// One table of the slice and its cold work.
struct Candidate {
    index: usize,
    columns: Result<ColumnLayout, usize>,
    /// Its rows in the slice, counted from its first.
    rows: Range<usize>,
    keys: Vec<u64>,
    /// Cells of rows in the slice that are not laid out yet, and what looking
    /// at the columns cost.
    unshaped: usize,
}

/// Decides which of the slice's tables are laid out as grids this frame.
pub(super) fn plan(ui: &egui::Ui, font: &egui::FontId, request: &Plan<'_>) -> Planned {
    let mut budget = FrameBudget::load(ui.ctx());
    let mut planned = Planned {
        columns: vec![None; request.tables.len()],
        row_keys: Vec::new(),
    };
    let (warm, cold): (Vec<Candidate>, Vec<Candidate>) = by_priority(request)
        .into_iter()
        .map(|index| candidate(ui, request, index, font, &mut budget))
        .partition(|candidate| candidate.columns.is_ok());
    for candidate in warm {
        budget.charge(candidate.unshaped);
        planned.accept(candidate.index, candidate.columns.ok(), candidate.keys);
    }
    for candidate in cold {
        let missing = candidate.columns.err().unwrap_or_default();
        if budget.admit(missing + candidate.unshaped) {
            let table = request.tables[candidate.index].as_ref();
            let columns = ColumnLayout::of(ui, table, &candidate.rows, font);
            planned.accept(candidate.index, Some(columns), candidate.keys);
        }
    }
    budget.store(ui.ctx());
    planned.row_keys.sort_unstable();
    planned
}

impl Planned {
    fn accept(&mut self, index: usize, columns: Option<ColumnLayout>, keys: Vec<u64>) {
        self.columns[index] = columns;
        self.row_keys.extend(keys);
    }
}

fn candidate(
    ui: &egui::Ui,
    request: &Plan<'_>,
    index: usize,
    font: &egui::FontId,
    budget: &mut FrameBudget,
) -> Candidate {
    let pixels_per_point = ui.ctx().pixels_per_point();
    let table = request.tables[index].as_ref();
    let slice = slice_rows(table, request.first_line, request.line_count);
    let first_row = (slice.start + request.first_line).saturating_sub(table.first_line());
    let rows = first_row..first_row + slice.len();
    let keys: Vec<u64> = table
        .rows()
        .range(rows.clone())
        .map(|row| text_key(row.text(), font, pixels_per_point))
        .collect();
    let drawn = request.drawn.map_or(&[][..], |parts| &parts.row_keys);
    let unshaped = keys
        .iter()
        .filter(|key| drawn.binary_search(key).is_err())
        .count();
    let may_add = budget.estimated < ESTIMATED_CELLS_PER_FRAME;
    let cached = ColumnLayout::cached(ui, table, &rows, font, may_add);
    budget.estimated += cached.added;
    Candidate {
        index,
        unshaped: unshaped * table.columns() + cached.cost(),
        columns: cached.columns,
        rows,
        keys,
    }
}

/// Table indices, nearest the focus line first (ties in document order).
fn by_priority(request: &Plan<'_>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..request.tables.len()).collect();
    if order.len() > 1 {
        let focus = request.focus.line(request.tree);
        order.sort_by_key(|&index| distance(&request.tables[index].lines(), focus));
    }
    order
}

/// Lines between `focus` and the nearest line of `lines` (0 inside).
fn distance(lines: &Range<usize>, focus: usize) -> usize {
    if focus < lines.start {
        lines.start - focus
    } else {
        focus.saturating_sub(lines.end.saturating_sub(1))
    }
}

/// What the frame numbered `frame` has spent.
#[derive(Clone, Copy, Default)]
struct FrameBudget {
    frame: u64,
    cells: usize,
    /// Tables with widths to measure laid out.
    cold_tables: usize,
    /// Cells whose glyph advances were added up.
    estimated: usize,
}

fn spent_id() -> egui::Id {
    egui::Id::unique("scratchpad.markdown_cold_table_cells")
}

impl FrameBudget {
    fn load(ctx: &egui::Context) -> Self {
        let frame = ctx.cumulative_frame_nr();
        ctx.data(|data| data.get_temp::<Self>(spent_id()))
            .filter(|spent| spent.frame == frame)
            .unwrap_or(Self {
                frame,
                ..Self::default()
            })
    }

    fn charge(&mut self, cells: usize) {
        self.cells = self.cells.saturating_add(cells);
    }

    /// Whether a table with widths to measure and `cost` cold cells may be
    /// laid out now (charging it if so).
    fn admit(&mut self, cost: usize) -> bool {
        let fits = self.cells.saturating_add(cost) <= COLD_CELLS_PER_FRAME
            || (self.cold_tables == 0 && self.cells <= FORCED_ALLOWANCE);
        if fits {
            self.charge(cost);
            self.cold_tables += 1;
        }
        fits
    }

    fn store(self, ctx: &egui::Context) {
        ctx.data_mut(|data| data.insert_temp(spent_id(), self));
    }
}

/// Cold cells spent in frame number `frame` of `ctx`, read once it is over
/// (zero if a later frame spent any since).
#[cfg(test)]
pub(in crate::app::ui::editor_content::native_editor) fn cold_cells_in_frame(
    ctx: &egui::Context,
    frame: u64,
) -> usize {
    ctx.data(|data| data.get_temp::<FrameBudget>(spent_id()))
        .filter(|spent| spent.frame == frame)
        .map_or(0, |spent| spent.cells)
}

/// Cells whose glyph advances were added up in frame number `frame`; see
/// [`cold_cells_in_frame`].
#[cfg(test)]
pub(in crate::app::ui::editor_content::native_editor) fn estimated_cells_in_frame(
    ctx: &egui::Context,
    frame: u64,
) -> usize {
    ctx.data(|data| data.get_temp::<FrameBudget>(spent_id()))
        .filter(|spent| spent.frame == frame)
        .map_or(0, |spent| spent.estimated)
}
