//! Which input events table rules take (see `native_editor::table_input`).
//! Shift with movement keys, Page Up and Down, Ctrl+Home and Ctrl+End,
//! undo and redo, copy, select all and IME preedit stay plain. Every key
//! that edits text has a table rule or is inert inside a cell.
use super::super::super::table_input::{CellText, Motion, TableAction, TableInput, TableOutcome};
use super::{PressedKeyEvent, RelevantInputEvent, history_direction};
use crate::app::domain::{BufferState, EditorViewState, PieceSource};
use eframe::egui;

/// Applies table rules to `event` if they govern it; a cut's text goes to
/// the clipboard here.
pub(super) fn dispatch(
    ui: &egui::Ui,
    event: &mut RelevantInputEvent,
    tables: &mut TableInput<'_>,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    let Some(action) = table_action(event) else {
        return TableOutcome::Plain;
    };
    match tables.apply(action, buffer, view) {
        TableOutcome::Cut(text) => {
            ui.copy_text(text);
            TableOutcome::Done { changed: true }
        }
        TableOutcome::Unavailable => {
            // Nothing changed; the next frame shows the grid as it now is.
            ui.ctx().request_repaint();
            TableOutcome::Done { changed: false }
        }
        outcome => outcome,
    }
}

fn table_action(event: &mut RelevantInputEvent) -> Option<TableAction<'_>> {
    match event {
        RelevantInputEvent::Text(text) => Some(TableAction::Insert {
            text: CellText::Owned(text),
            source: PieceSource::Edit,
        }),
        RelevantInputEvent::Paste(text) => Some(TableAction::Insert {
            text: CellText::Owned(text),
            source: PieceSource::Paste,
        }),
        RelevantInputEvent::Cut => Some(TableAction::Cut),
        RelevantInputEvent::Key(key) => key_action(*key),
        RelevantInputEvent::Copy | RelevantInputEvent::ImePreedit { .. } => None,
    }
}

fn key_action(key: PressedKeyEvent) -> Option<TableAction<'static>> {
    if history_direction(key).is_some() {
        return None;
    }
    let modifiers = key.modifiers;
    let word = modifiers.alt || modifiers.ctrl;
    match key.key {
        egui::Key::Enter => Some(TableAction::CellBelow),
        // Plain Tab indents whatever the modifiers; inside a cell, a Tab
        // with no table rule must not reach it.
        egui::Key::Tab if word || modifiers.command => Some(TableAction::Inert),
        egui::Key::Tab => Some(TableAction::NextCell {
            backward: modifiers.shift,
        }),
        egui::Key::Backspace => Some(TableAction::Delete {
            forward: false,
            word,
        }),
        egui::Key::Delete => Some(TableAction::Delete {
            forward: true,
            word,
        }),
        _ if modifiers.shift => None,
        egui::Key::ArrowLeft => Some(TableAction::Move(Motion::Left { word })),
        egui::Key::ArrowRight => Some(TableAction::Move(Motion::Right { word })),
        egui::Key::ArrowUp if !modifiers.command => Some(TableAction::Move(Motion::Up)),
        egui::Key::ArrowDown if !modifiers.command => Some(TableAction::Move(Motion::Down)),
        egui::Key::Home if !modifiers.command => Some(TableAction::Move(Motion::Home)),
        egui::Key::End if !modifiers.command => Some(TableAction::Move(Motion::End)),
        _ => None,
    }
}
