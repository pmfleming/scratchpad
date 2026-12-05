//! Row and column commands on the grid-table fixtures, applied as the
//! editor's context menu applies them (`apply_table_command_in_active_view`).
//! In the app the command runs inside the menu's frame, after the editor has
//! drawn, and the next frame lays the edited table out, so each command has
//! two measured scenarios:
//!
//! - [`CommandFrame::Apply`]: a frame with no input (the table is a cache
//!   hit) plus the command, timed together;
//! - [`CommandFrame::Layout`]: the frame after the command.
//!
//! Before each measured frame after the first, the previous command is
//! undone and a frame lays the table out again, untimed, so every command
//! acts on the same table. Insertions start from the fixture less one row
//! (or column), so they end at the cap shape; deletions start at it. The
//! caret is in the first cell of a body row near the top of the table.
use super::super::render::{PROFILE_SCREEN_SIZE, RenderPreparationSample, UiRenderFrameHarness};
use super::table_input::set_caret;
use super::tables::{TABLE_LINE, WIDEST_ROW};
use crate::ScratchpadApp;
use crate::app::app_state::workspace::editing::apply_table_command_in_active_view;
use crate::app::domain::markdown::TableCommand;
use std::time::Instant;

/// Which frame of a command a scenario measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandFrame {
    /// The frame in which the command is applied.
    Apply,
    /// The frame that lays the edited table out.
    Layout,
}

/// The Criterion group of `command`'s `frame`.
pub(super) fn group(command: TableCommand, frame: CommandFrame) -> &'static str {
    const GROUPS: [[&str; 2]; 6] = [
        [
            "editor_frame_table_insert_row_above_apply",
            "editor_frame_table_insert_row_above_layout",
        ],
        [
            "editor_frame_table_insert_row_below_apply",
            "editor_frame_table_insert_row_below_layout",
        ],
        [
            "editor_frame_table_insert_column_left_apply",
            "editor_frame_table_insert_column_left_layout",
        ],
        [
            "editor_frame_table_insert_column_right_apply",
            "editor_frame_table_insert_column_right_layout",
        ],
        [
            "editor_frame_table_delete_row_apply",
            "editor_frame_table_delete_row_layout",
        ],
        [
            "editor_frame_table_delete_column_apply",
            "editor_frame_table_delete_column_layout",
        ],
    ];
    GROUPS[command as usize][usize::from(frame == CommandFrame::Layout)]
}

/// Puts the caret in the first cell of a body row and, for an insertion,
/// removes a row (column) first, so the insertion ends at the cap shape.
/// Untimed; each step runs a frame first so the grid is drawn.
pub(super) fn prepare(frames: &mut UiRenderFrameHarness, command: TableCommand) {
    place_caret(frames);
    let inverse = match command {
        TableCommand::InsertRowAbove | TableCommand::InsertRowBelow => TableCommand::DeleteRow,
        TableCommand::InsertColumnLeft | TableCommand::InsertColumnRight => {
            TableCommand::DeleteColumn
        }
        TableCommand::DeleteRow | TableCommand::DeleteColumn => return,
    };
    apply_table_command_in_active_view(frames.app_mut(), inverse);
    place_caret(frames);
}

/// One measured frame of `command` (see the module documentation).
pub(super) fn frame(
    frames: &mut UiRenderFrameHarness,
    command: TableCommand,
    measured: CommandFrame,
    step: usize,
) -> RenderPreparationSample {
    if step > 0 {
        undo(frames.app_mut());
        idle_frame(frames);
    }
    match measured {
        CommandFrame::Apply => {
            let mut sample = frames
                .run_event_to_tessellation_frame(|frames| frames.timed_input(PROFILE_SCREEN_SIZE));
            let started = Instant::now();
            apply_table_command_in_active_view(frames.app_mut(), command);
            sample.elapsed_ns += started.elapsed().as_nanos();
            sample
        }
        CommandFrame::Layout => {
            apply_table_command_in_active_view(frames.app_mut(), command);
            frames.run_event_to_tessellation_frame(|frames| frames.timed_input(PROFILE_SCREEN_SIZE))
        }
    }
}

fn place_caret(frames: &mut UiRenderFrameHarness) {
    idle_frame(frames);
    // After the opening pipe and one padding space of the row's first cell.
    set_caret(frames.app_mut(), TABLE_LINE + WIDEST_ROW, 2);
    idle_frame(frames);
}

fn idle_frame(frames: &mut UiRenderFrameHarness) {
    frames.run_untimed_frame(frames.timed_input(PROFILE_SCREEN_SIZE));
}

/// Undoes the last command, recounting the document's lines exactly (the
/// recorded line-count update of an undo is not used here, so it cannot
/// drift over thousands of frames).
fn undo(app: &mut ScratchpadApp) {
    let Some(tab) = app.tab_manager.active_tab_mut() else {
        return;
    };
    let view_id = tab.layout.active_view_id;
    let Some((buffer, view)) = tab.buffer_and_view_mut(view_id) else {
        return;
    };
    if let Some(selection) = buffer.undo_last_text_operation() {
        buffer.refresh_text_metadata();
        view.set_cursor_range_anchored(buffer, selection);
        view.set_pending_cursor_range_anchored(buffer, selection);
    }
}
