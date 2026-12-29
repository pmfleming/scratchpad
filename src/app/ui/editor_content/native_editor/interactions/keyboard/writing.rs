//! Keys that go by the line they are pressed on, outside a table cell:
//! Enter goes on with its indentation and, with Markdown on, its list, and
//! Tab moves its list item in or out. The formatting keys are here as well.
use super::super::super::{CursorRange, editing, table_input::TableOutcome};
use super::{IndentationInput, PressedKeyEvent, RelevantInputEvent};
use crate::app::domain::buffer::{BULK_TEXT_BYTES, DocumentRevision};
use crate::app::domain::markdown::{DocumentFences, Emphasis};
use crate::app::domain::{BufferState, EditorViewState};
use crate::app::shortcut_keymap::ShortcutAction;
use eframe::egui;

/// Formats the selection. Does nothing with Markdown off (no `fences`).
pub(super) fn format(
    key: ShortcutAction,
    fences: Option<&mut DocumentFences>,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    let cursor = view.cursor_range.unwrap_or_default();
    let before = buffer.document().revision_key();
    if fences.is_some() {
        // What was typed before stays when the key is undone.
        buffer.document_mut().seal_history_group();
    }
    let next = fences.and_then(|fences| match key {
        ShortcutAction::FormatBold => {
            editing::apply_emphasis(buffer, &cursor, fences, Emphasis::Strong)
        }
        ShortcutAction::FormatItalic => {
            editing::apply_emphasis(buffer, &cursor, fences, Emphasis::Italic)
        }
        ShortcutAction::InsertLink => editing::apply_link(buffer, &cursor, fences),
        _ => None,
    });
    let outcome = done(next, &before, buffer, view);
    if let TableOutcome::Done { changed: true } = outcome {
        buffer.document_mut().seal_history_group();
    }
    outcome
}

/// Makes a link of the selected text when an address is pasted over it.
/// `None`: the event is something else.
pub(super) fn paste_link(
    event: &RelevantInputEvent,
    fences: Option<&mut DocumentFences>,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> Option<TableOutcome> {
    let (RelevantInputEvent::Paste(text), Some(fences)) = (event, fences) else {
        return None;
    };
    let cursor = view.cursor_range.unwrap_or_default();
    let before = buffer.document().revision_key();
    let next = editing::apply_link_paste(buffer, &cursor, fences, text)?;
    Some(done(Some(next), &before, buffer, view))
}

/// Puts the caret at `next`, if the key did something. Some keys only move
/// it: the text changed if it is not the one of `before`.
fn done(
    next: Option<CursorRange>,
    before: &DocumentRevision,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> TableOutcome {
    if let Some(next) = next {
        view.ime_preedit = None;
        view.set_cursor_range_anchored(buffer, next);
    }
    TableOutcome::Done {
        changed: buffer.document().revision_key() != *before,
    }
}

/// Applies `event` if it is such a key. `fences`: with Markdown on.
pub(super) fn dispatch(
    event: &RelevantInputEvent,
    fences: Option<&mut DocumentFences>,
    indentation: IndentationInput,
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
    let step = (indentation.style, indentation.width);
    let before = buffer.document().revision_key();
    let next = match (key, fences) {
        (egui::Key::Enter, fences) if modifiers.is_none() => {
            editing::apply_line_break(buffer, &cursor, fences, step)
        }
        (egui::Key::Tab, Some(fences)) if modifiers.is_none() || modifiers.shift_only() => {
            if editing::indentation_needs_preparation(buffer, &cursor) {
                return TableOutcome::Plain;
            }
            let outdent = modifiers.shift;
            match editing::apply_list_nesting(buffer, &cursor, fences, outdent, step) {
                None => return TableOutcome::Plain,
                next => next,
            }
        }
        _ => return TableOutcome::Plain,
    };
    // What is typed on the new line is undone before the line is.
    buffer.document_mut().seal_history_group();
    done(next, &before, buffer, view)
}
