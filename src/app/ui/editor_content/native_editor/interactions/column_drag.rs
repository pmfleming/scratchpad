//! Dragging the line at a table column's edge sets how wide the column is
//! shown; a double-click makes its width automatic again. It changes no text
//! (see `domain::markdown::TableViews`). Escape while dragging puts the
//! widths back.
//!
//! The edge that is dragged stays under the pointer: a column is resized at
//! its right line, and the lines left of it stay where they are. Under
//! right-to-left reading order, a table narrower than the text beside it ends
//! where the text does: there it is the left line. In a table whose columns
//! share the pane, the columns on the fixed side keep the width they have as
//! the drag starts, or they would give way to the one dragged; so do those
//! whose automatic width would change (`TableGeometry::kept_columns`).
use crate::app::domain::markdown::{TableView, TableViews};
use crate::app::domain::{PartedLayout, TableGeometry};
use crate::app::ui::editor_content::native_editor::TextEditOptions;
use crate::app::ui::editor_content::native_editor::layout::table_left;
use eframe::egui;

/// How near the line, in points, the pointer takes hold of it.
const REACH: f32 = 3.5;
/// A pointer held within this many points of where it was pressed is still.
const SETTLED: f32 = 2.0;

pub(in crate::app::ui::editor_content::native_editor) struct ColumnDragRequest<'a> {
    pub(in crate::app::ui::editor_content::native_editor) response: &'a egui::Response,
    pub(in crate::app::ui::editor_content::native_editor) galley: &'a egui::Galley,
    /// Where the galley is on screen.
    pub(in crate::app::ui::editor_content::native_editor) offset: egui::Pos2,
    pub(in crate::app::ui::editor_content::native_editor) options: TextEditOptions<'a>,
    pub(in crate::app::ui::editor_content::native_editor) tables: Option<&'a PartedLayout>,
    pub(in crate::app::ui::editor_content::native_editor) revision: u64,
    /// Width of the text area the tables are laid out for.
    pub(in crate::app::ui::editor_content::native_editor) pane_width: f32,
}

/// What the pointer does to the tables' columns in one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app::ui::editor_content::native_editor) struct ColumnDragOutcome {
    /// It is on a column's line, or holds one.
    pub(in crate::app::ui::editor_content::native_editor) on_line: bool,
    /// Its button is about a column's line, not about the text.
    pub(in crate::app::ui::editor_content::native_editor) taken: bool,
    /// Some widths changed.
    pub(in crate::app::ui::editor_content::native_editor) changed: bool,
}

/// A column's line held by the pointer.
#[derive(Clone, Debug)]
struct Held {
    /// The document line of the table's header, in the text at `revision`.
    first_line: usize,
    revision: u64,
    columns: usize,
    column: usize,
    /// The pointer's x, and the column's width with the pointer there.
    x: f32,
    width: f32,
    /// 1 when moving right widens the column, else -1.
    direction: f32,
    /// Widths to hold once the line moves, as shares of the pane's.
    fixed: Vec<(usize, f32)>,
    /// How the table was shown.
    before: Option<TableView>,
    /// Given up: the widths are put back, the button is not released yet.
    cancelled: bool,
    /// Size of the text. Zoomed, the line is no longer where it was taken.
    font_size: f32,
    /// The narrowest a column gets.
    least: f32,
    /// The pointer has moved from where it took hold: this is no click.
    moving: bool,
}

fn held_id(editor: egui::Id) -> egui::Id {
    editor.with("held_column")
}

/// Whether the pointer holds a column's line of the editor `editor`.
pub(crate) fn holds_column(ctx: &egui::Context, editor: egui::Id) -> bool {
    ctx.data(|data| data.get_temp::<Held>(held_id(editor)).is_some())
}

pub(in crate::app::ui::editor_content::native_editor) fn handle(
    ui: &egui::Ui,
    request: &ColumnDragRequest<'_>,
) -> ColumnDragOutcome {
    let Some(markdown) = request.options.markdown else {
        return ColumnDragOutcome::default();
    };
    let id = held_id(request.response.id);
    if let Some(held) = ui.data(|data| data.get_temp::<Held>(id)) {
        let Ok(mut fences) = markdown.fences.try_borrow_mut() else {
            return ColumnDragOutcome::default();
        };
        return held.go_on(ui, id, request, fences.views_mut());
    }
    let Some(line) = under_pointer(ui, request) else {
        return ColumnDragOutcome::default();
    };
    let mut outcome = ColumnDragOutcome {
        on_line: true,
        ..Default::default()
    };
    if !ui.input(|input| input.pointer.primary_pressed()) {
        return outcome;
    }
    outcome.taken = true;
    let Ok(mut fences) = markdown.fences.try_borrow_mut() else {
        return outcome;
    };
    let view = fences.views_mut().get(line.table.first_line).cloned();
    if let Some(held) = line.held(request, view) {
        ui.data_mut(|data| data.insert_temp(id, held));
    }
    outcome
}

impl Held {
    /// A frame of the drag, the one in which the button is released
    /// included.
    fn go_on(
        mut self,
        ui: &egui::Ui,
        id: egui::Id,
        request: &ColumnDragRequest<'_>,
        views: &mut TableViews,
    ) -> ColumnDragOutcome {
        let on_line = !self.cancelled;
        let stale = self.revision != request.revision
            || self.font_size != request.options.editor_font_id.size;
        let changed = !stale && on_line && self.follow_pointer(ui, request, views);
        if stale || !ui.input(|input| input.pointer.primary_down()) {
            ui.data_mut(|data| data.remove::<Self>(id));
        } else {
            ui.data_mut(|data| data.insert_temp(id, self));
        }
        ColumnDragOutcome {
            on_line,
            taken: true,
            changed,
        }
    }

    /// Does what the pointer and Escape say; whether some width changed.
    fn follow_pointer(
        &mut self,
        ui: &egui::Ui,
        request: &ColumnDragRequest<'_>,
        views: &mut TableViews,
    ) -> bool {
        if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            views.put(self.first_line, self.before.take());
            self.cancelled = true;
            return true;
        }
        if request.response.double_clicked() {
            views.set_widths(self.first_line, self.columns, [(self.column, None)]);
            return true;
        }
        let Some(at) = ui.input(|input| input.pointer.latest_pos()) else {
            return false;
        };
        self.moving |= (at.x - self.x).abs() >= SETTLED;
        self.moving && self.move_to(at.x, request.pane_width.max(1.0), views)
    }

    /// Sets the width that brings the line to `x` in a pane `pane_width`
    /// wide; whether that is another than now.
    fn move_to(&self, x: f32, pane_width: f32, views: &mut TableViews) -> bool {
        let moved = (x - self.x) * self.direction;
        let now = views
            .get(self.first_line)
            .and_then(|view| view.widths(self.columns).get(self.column).copied())
            .flatten();
        // Never narrower than a character, however far it is pulled.
        let share = (self.width + moved).max(self.least) / pane_width;
        if now == Some(share) {
            return false;
        }
        let fixed = self
            .fixed
            .iter()
            .map(|(column, share)| (*column, Some(*share)));
        views.set_widths(
            self.first_line,
            self.columns,
            fixed.chain([(self.column, Some(share))]),
        );
        true
    }
}

/// A column's line under the pointer.
struct Line<'a> {
    table: &'a TableGeometry,
    column: usize,
    /// It is the column's left line, and the table's right edge stays.
    right_fixed: bool,
    /// The pointer's x.
    x: f32,
}

fn under_pointer<'a>(ui: &egui::Ui, request: &ColumnDragRequest<'a>) -> Option<Line<'a>> {
    let tables = request.tables?;
    if !request.response.contains_pointer() || request.response.dragged() {
        return None;
    }
    let pointer = ui.input(|input| input.pointer.latest_pos())?;
    let pos = pointer - request.offset;
    let right_to_left = request.options.right_to_left_reading_order;
    // The widest of the rows is where the editor starts.
    let ends_with_text = |table: &TableGeometry| {
        let left = table_left(table, request.galley).unwrap_or_default();
        right_to_left && left > request.galley.rect.left() + 1.0
    };
    tables.tables.iter().find_map(|table| {
        let right_fixed = ends_with_text(table);
        Some(Line {
            table,
            column: line_at(table, request.galley, pos, right_fixed)?,
            right_fixed,
            x: pointer.x,
        })
    })
}

impl Line<'_> {
    /// The line as held by the pointer from now on, its table shown as `view`
    /// says.
    fn held(&self, request: &ColumnDragRequest<'_>, view: Option<TableView>) -> Option<Held> {
        let (table, column) = (self.table, self.column);
        let pane_width = request.pane_width.max(1.0);
        // From one line to the next.
        let width = |column: usize| Some(table.line_x(column + 1)? - table.line_x(column)?);
        let fixed = if !table.wraps {
            0..0
        } else if self.right_fixed {
            column + 1..table.columns
        } else {
            0..column
        };
        let kept = |other: &usize| {
            let bit = table.kept_columns.checked_shr(*other as u32).unwrap_or(0);
            *other != column && (fixed.contains(other) || bit & 1 == 1)
        };
        Some(Held {
            first_line: table.first_line,
            revision: request.revision,
            columns: table.columns,
            column,
            x: self.x,
            width: width(column)?,
            direction: if self.right_fixed { -1.0 } else { 1.0 },
            fixed: (0..table.columns)
                .filter(kept)
                .filter_map(|column| Some((column, width(column)? / pane_width)))
                .collect(),
            before: view,
            cancelled: false,
            font_size: request.options.editor_font_id.size,
            least: table.pipe_width + request.options.editor_font_id.size,
            moving: false,
        })
    }
}

/// The column of `table` whose line galley-local `pos` is on.
fn line_at(
    table: &TableGeometry,
    galley: &egui::Galley,
    pos: egui::Vec2,
    right_fixed: bool,
) -> Option<usize> {
    let top = table.y_range(galley, 0)?.min;
    let bottom = table
        .y_range(galley, table.row_count().checked_sub(1)?)?
        .max;
    if pos.y < top || pos.y >= bottom {
        return None;
    }
    let x = pos.x - table_left(table, galley)?;
    let distance = |column: usize| {
        let pipe = if right_fixed { column } else { column + 1 };
        Some((table.line_x(pipe)? - x).abs())
    };
    (0..table.columns)
        .filter_map(|column| Some((column, distance(column)?)))
        .filter(|(_, distance)| *distance <= REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(column, _)| column)
}
