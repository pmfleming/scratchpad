//! Where a view that was not scrolled is laid out (see [`StillView`]): zoomed
//! text, text edited above the view, and text gone to stay where they are on
//! screen, in every frame.
//!
//! Text of another size wraps into other rows. The first layout of it starts
//! with enough lines above the view, and once their rows are known it is
//! drawn with the same text at the view's top. The next frame then moves the
//! offset to where scrolling has that text, which nothing on screen shows.
use crate::app::ui::editor_content::{LineWindow, StillRows, StillView};
use crate::app::ui::scrolling::{self, DisplayRow, DisplaySnapshot};
use eframe::egui;

/// How much shorter than its text a line's rows may be, broken at words.
const ROW_FILL: f32 = 0.9;

/// What decides it.
pub(super) struct StillPlace<'a> {
    /// The rows the view's offset counts.
    pub(super) drawn: Option<&'a DisplaySnapshot>,
    /// How much larger the text is than when it was drawn.
    pub(super) grown: f32,
    /// The char of the text that stays at the view's top.
    pub(super) anchor: Option<usize>,
    pub(super) row_height: f32,
    pub(super) viewport_height: f32,
    pub(super) line_count: usize,
}

impl StillPlace<'_> {
    /// Whether the text has another size than when it was drawn.
    pub(super) fn zoomed(&self) -> bool {
        self.drawn.is_some() && self.grown != 1.0
    }

    /// The view whose offset by the rows drawn is `y`.
    pub(super) fn find(&self, y: f32) -> StillView {
        let Some((drawn, first_line)) = self
            .drawn
            .and_then(|drawn| Some((drawn, drawn.first_line()?)))
        else {
            return StillView::natural(y);
        };
        let place = if self.zoomed() {
            None
        } else {
            self.as_drawn(drawn, first_line, y)
                .or_else(|| self.where_scrolling_lays_out(drawn, y))
        };
        place
            .or_else(|| self.under_its_text(drawn, y))
            .unwrap_or_else(|| StillView::natural(y))
    }

    /// Whether the view stays as it was drawn at `y`.
    pub(super) fn is_settled(&self, y: f32) -> bool {
        let still = self.find(y);
        still.is_at(y) && matches!(still.rows, StillRows::Raised(_))
    }

    fn window(&self, y: f32) -> LineWindow {
        let size = egui::vec2(1.0, self.viewport_height);
        let viewport = egui::Rect::from_min_size(egui::pos2(0.0, y), size);
        LineWindow::of_viewport(viewport, self.row_height, self.line_count, false)
    }

    /// As it was drawn, if scrolling could have brought the view there.
    fn as_drawn(&self, drawn: &DisplaySnapshot, first_line: u32, y: f32) -> Option<StillView> {
        let raised = i64::from(first_line) - drawn.first_document_row();
        let of_line = 0..i64::from(drawn.rows_of(first_line)).max(1);
        let first_line = first_line as usize;
        let scrolled = first_line == self.window(y).first_line() && of_line.contains(&raised);
        scrolled.then_some(StillView {
            y,
            first_line: Some(first_line),
            rows: StillRows::Raised(raised),
        })
    }

    /// The offset scrolling has for the row that is at `y` now, or for one of
    /// the rows of the same line above, and how much higher than there the
    /// lines are drawn: the slice then starts at the line it does when the
    /// view is scrolled on. `None` if too few lines above were laid out.
    fn where_scrolling_lays_out(&self, drawn: &DisplaySnapshot, y: f32) -> Option<StillView> {
        let window = self.window(y);
        let (top, row) = self.top_row(drawn, y, self.row_height)?;
        let line_of = |row: u32| drawn.logical_line_for(DisplayRow(row));
        line_of(row)?;
        let above = window.above as u32;
        let start = row.saturating_sub(above);
        if row < above && line_of(0)? > 0 {
            return None;
        }
        let last = self.last_first_line(&window);
        let line = line_of(start)?.min(last as u32);
        let first_row = drawn.first_row_of(line)?;
        let raised = if line < last as u32 {
            start.saturating_sub(first_row)
        } else {
            0
        };
        let scroll_row = i64::from(line) + i64::from(row) - i64::from(first_row + raised);
        Some(StillView {
            y: (y + (scroll_row - top) as f32 * self.row_height).max(0.0),
            first_line: Some(line as usize),
            rows: StillRows::Raised(i64::from(raised)),
        })
    }

    /// With the text at `y` at the view's top, however many rows the lines
    /// above it wrap into now.
    fn under_its_text(&self, drawn: &DisplaySnapshot, y: f32) -> Option<StillView> {
        let (at_row, row) = self.top_row(drawn, y, drawn.row_height())?;
        let line = drawn.logical_line_for(DisplayRow(row))?;
        let shown = drawn.row_char_range(DisplayRow(row))?;
        let top = self
            .anchor
            .filter(|anchor| shown.contains(&(*anchor as u32)))
            .unwrap_or(shown.start as usize);
        let y = y / drawn.row_height() * self.row_height;
        let window = self.window(y);
        Some(StillView {
            y,
            first_line: Some(
                self.line_with_rows_above(drawn, (line, row), window.above)
                    .min(self.last_first_line(&window)),
            ),
            rows: StillRows::Under {
                top,
                line: line as usize,
                at_row,
                below: lines_below(drawn, (line, row), window.visible),
            },
        })
    }

    /// The first line of every slice at the end of the text.
    fn last_first_line(&self, window: &LineWindow) -> usize {
        let lines = window.visible + window.above;
        self.line_count.saturating_sub(lines)
    }

    /// The document row and the row drawn whose text is at `y`.
    fn top_row(&self, drawn: &DisplaySnapshot, y: f32, row_height: f32) -> Option<(i64, u32)> {
        // The offset may have been rounded to just above the row.
        let top = (y / row_height + 0.01).floor() as i64;
        let row = u32::try_from(top - drawn.first_document_row()).ok()?;
        (row < drawn.row_count()).then_some((top, row))
    }

    /// The line from which there are `above` rows above row `row` of `line`
    /// now, or some more.
    fn line_with_rows_above(
        &self,
        drawn: &DisplaySnapshot,
        (line, row): (u32, u32),
        above: usize,
    ) -> usize {
        // How many rows at least so many rows drawn are now.
        let now = |rows: u32| match rows {
            0 | 1 => rows as usize,
            _ if self.grown == 1.0 => rows as usize,
            _ => (((rows - 1) as f32 * self.grown * ROW_FILL) as usize).max(1),
        };
        let first_row = drawn.first_row_of(line).unwrap_or(row);
        let mut rows = now(row.saturating_sub(first_row));
        let mut line = line;
        while rows < above && line > 0 {
            line -= 1;
            // Those not laid out take a row each, or more.
            rows += now(drawn.rows_of(line).max(1));
        }
        line as usize
    }
}

/// How many lines to lay out below as many as the view has rows, from row
/// `row` of `line` on: the hidden row of a grid takes no room.
fn lines_below(drawn: &DisplaySnapshot, (line, row): (u32, u32), visible: usize) -> usize {
    let rows = row..drawn.row_count();
    let hidden = rows.filter(|row| !drawn.row_has_height(DisplayRow(*row)));
    let known = drawn.last_line().unwrap_or(line) - line;
    // At most one line in three is hidden.
    let unknown = (visible + 1).saturating_sub(known as usize);
    2 + hidden.count() + unknown.div_ceil(2)
}

/// Lets the scroll area go to `y`: it holds the offset back by the height the
/// text had last.
pub(super) fn keep_room(ui: &egui::Ui, scroll_id: egui::Id, y: f32) {
    let mut state = scrolling::ScrollState::load(ui, scroll_id);
    let least = y + state.viewport_size.y;
    if state.content_size.y < least {
        state.content_size.y = least;
        state.store(ui, scroll_id);
    }
}
