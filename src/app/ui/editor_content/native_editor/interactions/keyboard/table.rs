//! Which input events table rules take (see `native_editor::table_input`).
//! Shift with movement keys, Page Up and Down, Ctrl+Home and Ctrl+End,
//! undo and redo, and editing keys stay plain.
use super::super::super::table_input::{Motion, TableAction, TableInput, TableOutcome};
use super::{PressedKeyEvent, RelevantInputEvent};
use crate::app::domain::{BufferState, EditorViewState};
use eframe::egui;

/// Applies table rules to `event` if they govern it.
pub(super) fn dispatch(
    event: &RelevantInputEvent,
    tables: &mut TableInput<'_>,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    let RelevantInputEvent::Key(key) = event else {
        return TableOutcome::Plain;
    };
    match key_action(*key) {
        Some(action) => tables.apply(action, buffer, view),
        None => TableOutcome::Plain,
    }
}

fn key_action(key: PressedKeyEvent) -> Option<TableAction> {
    let modifiers = key.modifiers;
    let word = modifiers.alt || modifiers.ctrl;
    match key.key {
        egui::Key::Enter => Some(TableAction::CellBelow),
        egui::Key::Tab if !(word || modifiers.command) => Some(TableAction::NextCell {
            backward: modifiers.shift,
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
