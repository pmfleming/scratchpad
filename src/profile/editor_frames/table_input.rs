//! Input inside the grid-table fixtures: typing in a cell narrower than its
//! column (no column width changes), typing at the end of a column's widest
//! cell (its width crosses the 16 pt quantum on many keystrokes), Tab,
//! Shift+Tab, Enter and Up between cells, and adding a row at the bottom of
//! a table one row short of a cap (Tab in the last cell, then undo).
use super::super::render::{PROFILE_SCREEN_SIZE, UiRenderFrameHarness};
use super::EditorFrameInteraction;
use super::tables::{SHORT_ROW, TABLE_LINE, TableShape, WIDEST_ROW};
use crate::ScratchpadApp;
use crate::app::domain::markdown::{GridRow, cell_content};
use crate::app::domain::{CharCursor, CursorRange, CursorRevealMode};
use eframe::egui::{self, Key, Modifiers};

/// One frame's input.
#[derive(Clone, Copy)]
enum Step {
    Text(&'static str),
    Key(Key, Modifiers),
}

const TYPING: [Step; 10] = [
    Step::Text("h"),
    Step::Text("e"),
    Step::Text("l"),
    Step::Text("l"),
    Step::Text("o"),
    Step::Key(Key::Backspace, Modifiers::NONE),
    Step::Key(Key::Backspace, Modifiers::NONE),
    Step::Key(Key::Backspace, Modifiers::NONE),
    Step::Key(Key::Backspace, Modifiers::NONE),
    Step::Key(Key::Backspace, Modifiers::NONE),
];

/// From the first cell of [`WIDEST_ROW`] round to it again.
const NAVIGATION: [Step; 8] = [
    Step::Key(Key::Tab, Modifiers::NONE),
    Step::Key(Key::Tab, Modifiers::NONE),
    Step::Key(Key::Tab, Modifiers::NONE),
    Step::Key(Key::Tab, Modifiers::SHIFT),
    Step::Key(Key::Tab, Modifiers::SHIFT),
    Step::Key(Key::Tab, Modifiers::SHIFT),
    Step::Key(Key::Enter, Modifiers::NONE),
    Step::Key(Key::ArrowUp, Modifiers::NONE),
];

const ADD_ROW: [Step; 2] = [
    Step::Key(Key::Tab, Modifiers::NONE),
    Step::Key(Key::Z, Modifiers::COMMAND),
];

pub(super) fn is_table_input(interaction: EditorFrameInteraction) -> bool {
    matches!(
        interaction,
        EditorFrameInteraction::TableTyping
            | EditorFrameInteraction::TableTypingWidest
            | EditorFrameInteraction::TableNavigation
            | EditorFrameInteraction::TableAddRow
    )
}

/// The input of frame `step` of a table interaction.
pub(super) fn input(
    frames: &UiRenderFrameHarness,
    interaction: EditorFrameInteraction,
    step: usize,
) -> egui::RawInput {
    let script: &[Step] = match interaction {
        EditorFrameInteraction::TableNavigation => &NAVIGATION,
        EditorFrameInteraction::TableAddRow => &ADD_ROW,
        _ => &TYPING,
    };
    let mut input = frames.timed_input(PROFILE_SCREEN_SIZE);
    input.events.push(match script[step % script.len()] {
        Step::Text(text) => egui::Event::Text(text.to_owned()),
        Step::Key(key, modifiers) => egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        },
    });
    input
}

/// Puts the caret where `interaction` starts, untimed: after the letter of
/// the short cell (typing), at the end of the widest cell's content (typing
/// there), at the start of that cell's content (navigation), or, after
/// removing the table's last row, at the end of the new last row's last cell
/// (adding a row).
pub(super) fn place_caret(
    app: &mut ScratchpadApp,
    shape: TableShape,
    interaction: EditorFrameInteraction,
) {
    let (rows, columns, _) = shape.dimensions();
    let table = shape.table();
    let lines: Vec<&str> = table.lines().collect();
    if interaction == EditorFrameInteraction::TableAddRow {
        remove_line(app, TABLE_LINE + rows - 1);
    }
    let (row, column) = match interaction {
        EditorFrameInteraction::TableTyping => (SHORT_ROW, 0),
        EditorFrameInteraction::TableAddRow => (rows - 2, columns - 1),
        _ => (WIDEST_ROW, 0),
    };
    let Some(content) = lines
        .get(row)
        .and_then(|line| GridRow::parse(line))
        .and_then(|parsed| cell_content(&parsed, column))
    else {
        return;
    };
    let local = match interaction {
        EditorFrameInteraction::TableNavigation => content.start,
        _ => content.end,
    };
    set_caret(app, TABLE_LINE + row, local);
}

pub(super) fn set_caret(app: &mut ScratchpadApp, line: usize, local: usize) {
    let Some(tab) = app.tab_manager.active_tab_mut() else {
        return;
    };
    let line_start = tab
        .active_buffer()
        .document()
        .piece_tree()
        .line_lookup(line)
        .0;
    let caret = CursorRange::one(CharCursor::new(line_start + local));
    let view_id = tab.layout.active_view_id;
    if let Some((buffer, view)) = tab.buffer_and_view_mut(view_id) {
        view.set_cursor_range_anchored(buffer, caret);
        view.set_pending_cursor_range_anchored(buffer, caret);
        view.request_cursor_reveal(CursorRevealMode::Center);
    }
}

/// Removes document line `line` with its line break.
fn remove_line(app: &mut ScratchpadApp, line: usize) {
    let Some(tab) = app.tab_manager.active_tab_mut() else {
        return;
    };
    let buffer = tab.active_buffer_mut();
    let (start, len) = buffer.document().piece_tree().line_lookup(line);
    let caret = CursorRange::one(CharCursor::new(start));
    let _ =
        buffer.replace_char_ranges_with_undo(&[(start..start + len, String::new())], caret, caret);
}
