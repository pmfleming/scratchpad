//! Grid-table fixtures for the editor frame benches: a Markdown document
//! that opens with a table at the Phase 1 caps, visible at the top of the
//! pane, then prose; the preparation of cold (first-display) frames; and
//! sideways wheel input for the table wider than the pane.
use super::super::render::UiRenderFrameHarness;
use super::super::support::{install_profile_tab, repeat_line_to_target_size};
use crate::ScratchpadApp;
use crate::app::domain::{BufferState, CursorRange, CursorRevealMode, WorkspaceTab};
use eframe::egui;
use std::fmt::Write as _;

/// A table at the caps (at most 100 rows, 8 columns, 320 cells, 8 KiB). Each
/// is a grid, not plain source; all but [`Self::Wide40Cols8`] fit the bench
/// pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableShape {
    /// 40 rows of 8 columns (320 cells), about 5 KiB.
    Rows40Cols8,
    /// 80 rows of 4 columns (320 cells), about 7.5 KiB.
    Rows80Cols4,
    /// 100 rows of 3 columns, about 7.5 KiB.
    Rows100Cols3,
    /// 40 rows of 8 columns (320 cells) of long cells, about 7.9 KiB: at the
    /// caps and wider than the bench pane, so with word wrap on it widens
    /// the canvas.
    Wide40Cols8,
    /// 120 rows of 4 columns, over the row, cell and byte caps: a pipe block
    /// shown as plain source.
    OverCap,
}

impl TableShape {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 3] = [Self::Rows40Cols8, Self::Rows80Cols4, Self::Rows100Cols3];

    /// Rows (header and delimiter included), columns, and chars per cell.
    #[must_use]
    pub(crate) fn dimensions(self) -> (usize, usize, usize) {
        match self {
            Self::Rows40Cols8 => (40, 8, 14),
            Self::Rows80Cols4 => (80, 4, 22),
            Self::Rows100Cols3 => (100, 3, 24),
            Self::Wide40Cols8 => (40, 8, 24),
            Self::OverCap => (120, 4, 18),
        }
    }

    #[must_use]
    pub(crate) fn id(self, markdown: bool) -> &'static str {
        match (self, markdown) {
            (Self::Rows40Cols8, true) => "markdown_table_40x8",
            (Self::Rows80Cols4, true) => "markdown_table_80x4",
            (Self::Rows100Cols3, true) => "markdown_table_100x3",
            (Self::Rows40Cols8, false) => "markdown_table_40x8_off",
            (Self::Rows80Cols4, false) => "markdown_table_80x4_off",
            (Self::Rows100Cols3, false) => "markdown_table_100x3_off",
            (Self::Wide40Cols8, true) => "markdown_table_wide_40x8",
            (Self::Wide40Cols8, false) => "markdown_table_wide_40x8_off",
            (Self::OverCap, true) => "markdown_table_overcap",
            (Self::OverCap, false) => "markdown_table_overcap_off",
        }
    }

    /// The table: a header, a delimiter and body rows of unique cells, but for
    /// the first cell of `SHORT_ROW` (one letter, narrower than its column)
    /// and of `WIDEST_ROW` (the widest of its column).
    #[must_use]
    pub(crate) fn table(self) -> String {
        let (rows, columns, cell_chars) = self.dimensions();
        let mut table = String::new();
        for row in 0..rows {
            table.push('|');
            for column in 0..columns {
                let cell = match (row, column) {
                    (1, _) => "-".repeat(cell_chars),
                    (SHORT_ROW, 0) => " a ".to_owned(),
                    (WIDEST_ROW, 0) => cell_text(row, column, cell_chars + 3),
                    _ => cell_text(row, column, cell_chars),
                };
                let _ = write!(table, "{cell}|");
            }
            table.push('\n');
        }
        table
    }

    /// Document line of the prose line just below the table's blank line.
    #[must_use]
    pub(crate) fn line_below(self) -> usize {
        LEAD_LINES + self.dimensions().0 + 1
    }
}

/// The body row whose first cell is one letter.
pub(super) const SHORT_ROW: usize = 2;
/// The body row whose first cell is the widest of its column.
pub(super) const WIDEST_ROW: usize = 3;
/// Document line of the table's header row.
pub(super) const TABLE_LINE: usize = LEAD_LINES;

const LEAD: &str = "Notes before the table, on one line.\n\n";
const LEAD_LINES: usize = 2;
const TRAILING_PROSE: &str = "Prose after the table, long enough to wrap across rows at an ordinary \
pane width so the document reads like real notes with a table near the top. A short line follows.\n\n";

/// ` r{row}c{column} ` padded with letters to `chars` chars.
fn cell_text(row: usize, column: usize, chars: usize) -> String {
    let mut cell = format!(" r{row}c{column} ");
    let filler = "abcdefghijklmnopqrstuvwxyz";
    let missing = chars.saturating_sub(cell.len() + 1);
    cell.push_str(&filler[..missing.min(filler.len())]);
    cell.push(' ');
    cell
}

/// The document: a line, a blank line, the table, a blank line, then prose
/// up to `bytes`.
#[must_use]
pub fn table_document(shape: TableShape, bytes: usize) -> String {
    let mut text = String::from(LEAD);
    text.push_str(&shape.table());
    text.push('\n');
    let rest = bytes.saturating_sub(text.len());
    text.push_str(&repeat_line_to_target_size(TRAILING_PROSE, rest));
    text
}

pub(super) fn install(app: &mut ScratchpadApp, shape: TableShape, markdown: bool, bytes: usize) {
    let mut buffer = BufferState::new(
        "editor_frames_table.md".to_owned(),
        table_document(shape, bytes),
        None,
    );
    buffer.markdown = markdown;
    install_profile_tab(app, WorkspaceTab::new(buffer), |_| ());
}

/// Puts the active view's caret at the start of the prose line below the
/// table, so typing edits next to the table, not in it.
pub(super) fn place_caret_below(app: &mut ScratchpadApp, shape: TableShape) {
    let Some(tab) = app.tab_manager.active_tab_mut() else {
        return;
    };
    let line_start = tab
        .active_buffer()
        .document()
        .piece_tree()
        .line_lookup(shape.line_below())
        .0;
    let view_id = tab.layout.active_view_id;
    if let Some((buffer, view)) = tab.buffer_and_view_mut(view_id) {
        view.set_cursor_range_anchored(buffer, caret(line_start));
        view.set_pending_cursor_range_anchored(buffer, caret(line_start));
        view.request_cursor_reveal(CursorRevealMode::Center);
    }
}

/// Prepares a first-display frame, untimed: the view's layout cache, the
/// width cache and the table locator forget everything, and an empty egui
/// pass makes egui drop every galley it cached (its font atlas stays, as it
/// does when a document is first shown in a running app).
pub(super) fn make_cold(frames: &mut UiRenderFrameHarness) {
    let app = frames.app_mut();
    if let Some(tab) = app.tab_manager.active_tab_mut() {
        let buffer_id = tab.active_buffer().id;
        let view_id = tab.layout.active_view_id;
        if let Some(view) = tab.layout.view_mut(view_id) {
            view.layout_cache.clear();
        }
        let registry = &mut app.state.background_io.markdown_fences;
        if let Some(mut fences) = registry.take(buffer_id) {
            fences.forget_tables();
            registry.put_back(buffer_id, fences);
        }
    }
    crate::app::ui::editor_content::forget_table_widths();
    frames.run_empty_pass();
}

/// The selection a caret at `index` makes.
fn caret(index: usize) -> CursorRange {
    CursorRange::one(crate::app::domain::CharCursor::new(index))
}

/// A sideways wheel event over `pointer`: towards the end of the lines for
/// 8 frames, then back for 8, so the view keeps moving inside the few
/// hundred pixels a table at the caps is wider than the bench pane.
pub(super) fn sideways_input(
    frames: &UiRenderFrameHarness,
    pointer: egui::Pos2,
    step: usize,
) -> egui::RawInput {
    let direction = if (step / 8).is_multiple_of(2) {
        -1.0
    } else {
        1.0
    };
    let mut input = frames.timed_input(super::super::render::PROFILE_SCREEN_SIZE);
    input.events.push(egui::Event::PointerMoved(pointer));
    input.events.push(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(24.0 * direction, 0.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::default(),
    });
    input
}
