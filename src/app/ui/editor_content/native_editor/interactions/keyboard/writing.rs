//! Keys that go by the line they are pressed on, outside a table cell:
//! Enter goes on with its indentation and, with Markdown on, its list.
use super::super::super::{editing, table_input::TableOutcome};
use super::{PressedKeyEvent, RelevantInputEvent};
use crate::app::domain::buffer::BULK_TEXT_BYTES;
use crate::app::domain::markdown::DocumentFences;
use crate::app::domain::{BufferState, EditorViewState};
use eframe::egui;

/// Applies `event` if it is such a key. `fences`: with Markdown on.
pub(super) fn dispatch(
    event: &RelevantInputEvent,
    fences: Option<&mut DocumentFences>,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    let RelevantInputEvent::Key(PressedKeyEvent { key, modifiers }) = *event else {
        return TableOutcome::Plain;
    };
    let cursor = view.cursor_range.unwrap_or_default();
    // A selection this large is replaced on the background worker.
    if cursor.as_sorted_char_range().len() >= BULK_TEXT_BYTES / 4 {
        return TableOutcome::Plain;
    }
    let next = match key {
        egui::Key::Enter if modifiers.is_none() => {
            editing::apply_line_break(buffer, &cursor, fences)
        }
        _ => return TableOutcome::Plain,
    };
    if let Some(next) = next {
        view.ime_preedit = None;
        view.set_cursor_range_anchored(buffer, next);
    }
    TableOutcome::Done {
        changed: next.is_some(),
    }
}
