//! A store-backed Markdown document of adjacent grid tables at the caps
//! (40 rows of 8 columns, about 7.3 KiB each, every cell's text distinct),
//! so one laid-out slice holds two or three tables at once. Their rows are
//! wider than the bench pane, so with word wrap on they widen the canvas.
//!
//! The jump interaction moves the caret 137 lines down every
//! [`JUMP_CYCLE`] frames, into tables nothing has measured, laid out or
//! located yet (the caches are emptied untimed first, as for first display),
//! and keeps measuring the frames after the jump, which finish any table
//! work the jump frame left. At the end of the document the caret goes back
//! to the top untimed: a jump up lays out everything between the caret and
//! the old viewport in one slice (`viewport_text_slice` keeps the old end
//! line), with Markdown on or off, which is not what this measures.
use super::super::render::store_backed_buffer_from_path;
use super::super::render::{PROFILE_SCREEN_SIZE, UiRenderFrameHarness};
use super::super::support::install_profile_tab;
use super::table_input::set_caret;
use super::tables::make_cold;
use crate::ScratchpadApp;
use crate::app::domain::WorkspaceTab;
use std::fmt::Write as _;
use std::path::Path;

/// Tables in the document.
pub(crate) const ADJACENT_TABLES: usize = 60;
const ROWS: usize = 40;
const COLUMNS: usize = 8;
/// One table and the blank line after it.
const TABLE_LINES: usize = ROWS + 1;
const LEAD: &str = "Lead line.\n\n";
const LEAD_LINES: usize = 2;
/// Frames per jump: the jump, then frames with no input.
pub(crate) const JUMP_CYCLE: usize = 4;
/// Lines the caret moves down per jump: more than a slice, so every jump
/// lands among tables the previous slice did not hold.
const JUMP_LINES: usize = 137;

/// The document's text.
#[must_use]
pub(crate) fn document() -> String {
    let mut text = String::from(LEAD);
    for table in 0..ADJACENT_TABLES {
        for row in 0..ROWS {
            if row == 1 {
                text.push_str(&"|---".repeat(COLUMNS));
            } else {
                for column in 0..COLUMNS {
                    let _ = write!(text, "| t{table:03}r{row:02}c{column}abcdefghijk ");
                }
            }
            text.push_str("|\n");
        }
        text.push('\n');
    }
    text
}

/// The document's bytes.
#[must_use]
pub(crate) fn document_bytes() -> usize {
    document().len()
}

pub(super) fn install(app: &mut ScratchpadApp, session_root: &Path) {
    let path = session_root.join("adjacent-tables.md");
    std::fs::create_dir_all(session_root).unwrap();
    std::fs::write(&path, document()).unwrap();
    let mut buffer = store_backed_buffer_from_path(app, &path);
    buffer.markdown = true;
    install_profile_tab(app, WorkspaceTab::new(buffer), |_| ());
}

/// Puts the caret on the blank line between the 10th and 11th tables, so
/// the slice holds the ends of both and the frames below see two tables.
pub(super) fn place_caret(app: &mut ScratchpadApp) {
    set_caret(app, LEAD_LINES + 10 * TABLE_LINES - 1, 0);
}

/// Frame `step` of the jump interaction: on the first frame of each cycle,
/// untimed, every cache is emptied and the caret moves to the next jump
/// target; every frame is then run with no input and timed.
pub(super) fn jump_frame(
    frames: &mut UiRenderFrameHarness,
    step: usize,
) -> super::super::render::RenderPreparationSample {
    if step.is_multiple_of(JUMP_CYCLE) {
        let jump = step / JUMP_CYCLE;
        if jump > 0 && jump_target(jump) < jump_target(jump - 1) {
            // Back to the top first, untimed: every timed jump goes down.
            set_caret(frames.app_mut(), 0, 0);
            for _ in 0..JUMP_CYCLE {
                frames.run_untimed_frame(frames.timed_input(PROFILE_SCREEN_SIZE));
            }
        }
        make_cold(frames);
        set_caret(frames.app_mut(), jump_target(jump), 0);
    }
    frames.run_event_to_tessellation_frame(|frames| frames.timed_input(PROFILE_SCREEN_SIZE))
}

/// The line jump `jump` lands on, cycling through the document.
fn jump_target(jump: usize) -> usize {
    let span = ADJACENT_TABLES * TABLE_LINES - 2 * TABLE_LINES;
    LEAD_LINES + 20 + (jump * JUMP_LINES) % span
}
