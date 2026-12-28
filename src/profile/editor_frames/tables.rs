//! Grid-table fixtures for the editor frame benches: a Markdown document
//! that opens with a table, visible at the top of the pane, then prose; the
//! preparation of cold (first-display) frames; and sideways wheel input for
//! the table wider than the pane.
use super::super::render::UiRenderFrameHarness;
use super::super::support::{install_profile_tab, repeat_line_to_target_size};
use crate::ScratchpadApp;
use crate::app::domain::markdown::SavedTables;
use crate::app::domain::{BufferState, CursorRange, CursorRevealMode, WorkspaceTab};
use eframe::egui;
use std::fmt::Write as _;

/// The shape of a fixture's table: everyday ones of up to 320 cells, whose
/// every cell is shaped for the column widths, and large ones. Each is a
/// grid but [`Self::OverCap`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableShape {
    /// 40 rows of 8 columns (320 cells), about 5 KiB.
    Rows40Cols8,
    /// 80 rows of 4 columns (320 cells), about 7.5 KiB.
    Rows80Cols4,
    /// 100 rows of 3 columns, about 7.5 KiB.
    Rows100Cols3,
    /// 40 rows of 8 columns (320 cells) of long cells, about 7.9 KiB: wider
    /// than the bench pane, and told not to wrap, so it widens the canvas.
    Wide40Cols8,
    /// 40 rows of 6 columns of cells too long for the bench pane: word wrap
    /// wraps them.
    Wrapped40Cols6,
    /// 120 rows of 4 columns, the last row with a cell too many: a pipe
    /// block shown as plain source.
    OverCap,
    /// 5,000 rows of 4 columns, about 460 KiB: the most rows and cells that
    /// the status bar does not warn of.
    Rows5000Cols4,
    /// 600 rows of 32 columns, about 280 KiB: the most columns that the
    /// status bar does not warn of.
    Rows600Cols32,
    /// 50,000 rows of 4 columns, about 4.4 MiB: the most rows and cells of a
    /// grid.
    Rows50000Cols4,
    /// 2,000 rows of 100 columns, about 2.9 MiB: the most columns and cells
    /// of a grid.
    Rows2000Cols100,
}

impl TableShape {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 7] = [
        Self::Rows40Cols8,
        Self::Rows80Cols4,
        Self::Rows100Cols3,
        Self::Rows5000Cols4,
        Self::Rows600Cols32,
        Self::Rows50000Cols4,
        Self::Rows2000Cols100,
    ];

    /// Rows (header and delimiter included), columns, and chars per cell.
    #[must_use]
    pub(crate) fn dimensions(self) -> (usize, usize, usize) {
        match self {
            Self::Rows40Cols8 => (40, 8, 14),
            Self::Rows80Cols4 => (80, 4, 22),
            Self::Rows100Cols3 => (100, 3, 24),
            Self::Wide40Cols8 => (40, 8, 24),
            Self::Wrapped40Cols6 => (40, 6, 48),
            Self::OverCap => (120, 4, 18),
            Self::Rows5000Cols4 => (5_000, 4, 22),
            Self::Rows50000Cols4 => (50_000, 4, 22),
            Self::Rows600Cols32 => (600, 32, 14),
            Self::Rows2000Cols100 => (2_000, 100, 14),
        }
    }

    #[must_use]
    pub(crate) fn id(self, markdown: bool) -> &'static str {
        let (on, off) = match self {
            Self::Rows40Cols8 => ("markdown_table_40x8", "markdown_table_40x8_off"),
            Self::Rows80Cols4 => ("markdown_table_80x4", "markdown_table_80x4_off"),
            Self::Rows100Cols3 => ("markdown_table_100x3", "markdown_table_100x3_off"),
            Self::Wide40Cols8 => ("markdown_table_wide_40x8", "markdown_table_wide_40x8_off"),
            Self::Wrapped40Cols6 => (
                "markdown_table_wrapped_40x6",
                "markdown_table_wrapped_40x6_off",
            ),
            Self::OverCap => ("markdown_table_overcap", "markdown_table_overcap_off"),
            Self::Rows5000Cols4 => ("markdown_table_5000x4", "markdown_table_5000x4_off"),
            Self::Rows600Cols32 => ("markdown_table_600x32", "markdown_table_600x32_off"),
            Self::Rows50000Cols4 => ("markdown_table_50000x4", "markdown_table_50000x4_off"),
            Self::Rows2000Cols100 => ("markdown_table_2000x100", "markdown_table_2000x100_off"),
        };
        if markdown { on } else { off }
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
            if self == Self::OverCap && row + 1 == rows {
                table.push_str(" extra |");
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
    if shape == TableShape::Wide40Cols8 {
        buffer.tables = Some(SavedTables::wrapping(LEAD_LINES, false));
    }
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
