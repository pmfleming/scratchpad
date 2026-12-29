mod table;
mod writing;

use super::super::table_input::{TableInput, TableOutcome};
use super::super::tall_lines::TallGalley;
use super::super::{CursorRange, cursor, editing, hidden_rows, select_all_cursor};
use super::KeyboardInputRequest;
use crate::app::domain::markdown::DocumentFences;
use crate::app::domain::{BufferState, EditorViewState, ImePreeditState, PieceSource};
use crate::app::services::settings_store::IndentationStyle;
use crate::app::shortcut_keymap::ShortcutAction;
use crate::app::shortcut_tooltips::{KeyOwner, key_owner};
use eframe::egui;

#[derive(Clone, Copy)]
struct IndentationInput {
    style: IndentationStyle,
    width: u8,
}

#[derive(Clone, Copy)]
struct KeyboardInputContext {
    total_chars: usize,
    indentation: IndentationInput,
}

#[derive(Clone, Copy, Debug)]
struct PressedKeyEvent {
    key: egui::Key,
    modifiers: egui::Modifiers,
}

#[derive(Debug)]
enum RelevantInputEvent {
    Text(String),
    ImePreedit {
        text: String,
        active_range_chars: Option<std::ops::Range<usize>>,
    },

    Key(PressedKeyEvent),
    Copy,
    Cut,
    Paste(String),
}

pub(super) fn handle_keyboard_events(
    ui: &mut egui::Ui,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    request: KeyboardInputRequest<'_>,
) -> bool {
    let mut fences = request.fences.and_then(|cell| cell.try_borrow_mut().ok());
    let fences = fences.as_deref_mut();
    let revision = buffer.document_revision();
    let rules = match (fences, request.drawn) {
        (Some(fences), Some(drawn)) => {
            let tall = TallGalley::of(request.galley, Some(drawn));
            let tables = TableInput::new(fences, drawn, revision);
            LineRules::Tables(tables.with_rows(tall, request.char_offset_base))
        }
        (Some(fences), None) => LineRules::Markdown(fences),
        (None, _) => LineRules::Plain,
    };
    handle_keyboard_events_with(
        ui,
        buffer,
        view,
        KeyboardPass {
            indentation: IndentationInput {
                style: request.indentation_style,
                width: request.indentation_width,
            },
            rules,
        },
        |key_event, buffer, cursor, preferred_cursor_x| {
            let result = cursor::apply_cursor_movement(cursor::CursorMovementRequest {
                cursor,
                key: key_event.key,
                modifiers: &key_event.modifiers,
                galley: request.galley,
                page_jump_rows: request.page_jump_rows,
                total_chars: request.total_chars,
                piece_tree: buffer.document().piece_tree(),
                char_offset_base: request.char_offset_base,
                slice_chars: request.slice_chars,
                display_map: request.display_map,
                preferred_cursor_x,
                tall: TallGalley::of(request.galley, request.drawn),
            })?;
            Some(match request.drawn {
                Some(drawn) => hidden_rows::keep_moving(
                    result,
                    key_event.key,
                    request.galley,
                    Some(drawn),
                    request.char_offset_base..request.char_offset_base + request.slice_chars,
                ),
                None => result,
            })
        },
    )
}

/// What one keyboard pass carries besides its events.
struct KeyboardPass<'t> {
    indentation: IndentationInput,
    rules: LineRules<'t>,
}

/// What the line a key is pressed on may change about it.
enum LineRules<'t> {
    /// Markdown is off.
    Plain,
    /// Markdown is on, and this frame drew no grid.
    Markdown(&'t mut DocumentFences),
    Tables(TableInput<'t>),
}

impl<'t> LineRules<'t> {
    fn tables(&mut self) -> Option<&mut TableInput<'t>> {
        match self {
            Self::Tables(tables) => Some(tables),
            _ => None,
        }
    }

    fn fences(&mut self) -> Option<&mut DocumentFences> {
        match self {
            Self::Plain => None,
            Self::Markdown(fences) => Some(fences),
            Self::Tables(tables) => Some(tables.fences()),
        }
    }
}

fn handle_keyboard_events_with(
    ui: &mut egui::Ui,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    mut pass: KeyboardPass<'_>,
    mut handle_movement_event: impl FnMut(
        PressedKeyEvent,
        &mut BufferState,
        &CursorRange,
        Option<f32>,
    ) -> Option<cursor::CursorMovementResult>,
) -> bool {
    let events = relevant_input_events(ui, view);
    let context = KeyboardInputContext {
        total_chars: buffer.current_file_length().chars,
        indentation: pass.indentation,
    };
    let mut changed = false;
    let mut deferring = false;

    for (raw, action) in events {
        // Table rules never act on a grid laid out before another edit of
        // this frame: the rest of the frame's events wait for the next one.
        deferring = deferring || pass.must_defer(buffer, view);
        if deferring || buffer.is_preparing_text() {
            view.deferred_editor_events.push(raw);
            continue;
        }
        let Some(mut event) = relevant_input_event(raw) else {
            continue;
        };
        let scrubber_visibility = scrubber_visibility_for_event(&event);
        let outcome = pass.dispatch(ui, (&mut event, action), buffer, view);
        changed |= finish_event(
            ui,
            event,
            outcome,
            EventTarget {
                buffer,
                view,
                context,
            },
            &mut handle_movement_event,
        );
        if let Some(show) = scrubber_visibility {
            note_scrubber_event(buffer, show);
        }
    }
    if deferring {
        ui.ctx().request_repaint();
    }

    changed
}

impl KeyboardPass<'_> {
    /// Applies `event` by the rules for writing and tables, if one is for it.
    fn dispatch(
        &mut self,
        ui: &egui::Ui,
        (event, action): (&mut RelevantInputEvent, Option<ShortcutAction>),
        buffer: &mut BufferState,
        view: &mut EditorViewState,
    ) -> TableOutcome {
        if let Some(action) = action {
            return writing::format(action, self.rules.fences(), buffer, view);
        }
        if let Some(pasted) = writing::paste_link(event, self.rules.fences(), buffer, view) {
            return pasted;
        }
        if let Some(tables) = self.rules.tables() {
            let outcome = table::dispatch(ui, event, tables, buffer, view);
            if !matches!(outcome, TableOutcome::Plain) {
                return outcome;
            }
        }
        writing::dispatch(event, self.rules.fences(), self.indentation, buffer, view)
    }

    fn must_defer(&mut self, buffer: &mut BufferState, view: &EditorViewState) -> bool {
        self.rules
            .tables()
            .is_some_and(|tables| tables.must_defer(buffer, view))
    }
}

/// Records whether the event shows the history scrubber (a replay) or hides
/// it (an edit).
fn note_scrubber_event(buffer: &mut BufferState, show: bool) {
    use crate::app::domain::buffer::TextHistoryEvent;
    buffer.note_text_history_event(if show {
        TextHistoryEvent::Replay
    } else {
        TextHistoryEvent::Edit
    });
}

struct EventTarget<'a> {
    buffer: &'a mut BufferState,
    view: &'a mut EditorViewState,
    context: KeyboardInputContext,
}

/// The plain handling of an event table rules did not take.
fn finish_event(
    ui: &mut egui::Ui,
    event: RelevantInputEvent,
    outcome: TableOutcome,
    target: EventTarget<'_>,
    handle_movement_event: &mut impl FnMut(
        PressedKeyEvent,
        &mut BufferState,
        &CursorRange,
        Option<f32>,
    ) -> Option<cursor::CursorMovementResult>,
) -> bool {
    let EventTarget {
        buffer,
        view,
        context,
    } = target;
    match (outcome, event) {
        (TableOutcome::Done { changed }, _) => changed,
        (TableOutcome::Cut(_), _) => true,
        (TableOutcome::Unavailable, _) => false,
        (TableOutcome::Plain, event) => {
            handle_relevant_input_event(ui, event, buffer, view, context, handle_movement_event)
        }
    }
}

fn scrubber_visibility_for_event(event: &RelevantInputEvent) -> Option<bool> {
    match event {
        RelevantInputEvent::Key(key) if history_direction(*key).is_some() => Some(true),
        RelevantInputEvent::Text(_) | RelevantInputEvent::Paste(_) | RelevantInputEvent::Cut => {
            Some(false)
        }
        RelevantInputEvent::ImePreedit { text, .. } if !text.is_empty() => Some(false),
        RelevantInputEvent::Key(key)
            if matches!(
                key.key,
                egui::Key::Backspace | egui::Key::Delete | egui::Key::Enter | egui::Key::Tab
            ) =>
        {
            Some(false)
        }
        _ => None,
    }
}

fn handle_relevant_input_event(
    ui: &mut egui::Ui,
    event: RelevantInputEvent,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    context: KeyboardInputContext,
    handle_movement_event: &mut impl FnMut(
        PressedKeyEvent,
        &mut BufferState,
        &CursorRange,
        Option<f32>,
    ) -> Option<cursor::CursorMovementResult>,
) -> bool {
    let cursor = view.cursor_range.unwrap_or_default();

    match event {
        RelevantInputEvent::Text(text) => {
            insert_or_queue_text(buffer, view, &cursor, text, PieceSource::Edit)
        }
        RelevantInputEvent::ImePreedit {
            text,
            active_range_chars,
        } => {
            view.ime_preedit =
                (!text.is_empty()).then(|| ImePreeditState::new(text, active_range_chars));
            false
        }
        RelevantInputEvent::Key(key_event) => handle_key_event(
            ui,
            key_event,
            buffer,
            view,
            &cursor,
            context,
            handle_movement_event,
        ),
        RelevantInputEvent::Copy if is_large_clipboard_selection(&cursor) => {
            queue_clipboard(ui, buffer, view, &cursor, false);
            false
        }
        RelevantInputEvent::Copy => {
            copy_selection(ui, buffer, &cursor);
            false
        }
        RelevantInputEvent::Cut if cursor.is_empty() => false,
        RelevantInputEvent::Cut if is_large_clipboard_selection(&cursor) => {
            queue_clipboard(ui, buffer, view, &cursor, true);
            false
        }
        RelevantInputEvent::Cut => {
            let Some((new_cursor, selected)) = editing::apply_cut(buffer, &cursor) else {
                return false;
            };
            ui.copy_text(selected);
            view.set_cursor_range_anchored(buffer, new_cursor);
            true
        }
        RelevantInputEvent::Paste(text) => {
            insert_or_queue_text(buffer, view, &cursor, text, PieceSource::Paste)
        }
    }
}

/// Selections this large are copied or cut on the background edit worker.
const LARGE_CLIPBOARD_CHARS: usize = 64 * 1024;

fn is_large_clipboard_selection(cursor: &CursorRange) -> bool {
    cursor.as_sorted_char_range().len() >= LARGE_CLIPBOARD_CHARS
}

/// Insert typed or pasted text, or queue bulk edits for background preparation.
/// Returns whether the buffer changed this frame.
fn insert_or_queue_text(
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    cursor: &CursorRange,
    text: String,
    source: PieceSource,
) -> bool {
    use crate::app::domain::buffer::BULK_TEXT_BYTES;
    let bulk =
        text.len() >= BULK_TEXT_BYTES || cursor.as_sorted_char_range().len() >= BULK_TEXT_BYTES / 4;
    if !bulk {
        return insert_text_with_source(buffer, view, cursor, &text, source);
    }
    let (start, end) = cursor.sorted_indices();
    buffer.queue_text_preparation(
        vec![(start..end, text)],
        *cursor,
        None,
        source,
        Some(view.id),
    );
    false
}

fn handle_key_event(
    ui: &mut egui::Ui,
    key_event: PressedKeyEvent,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    cursor: &CursorRange,
    context: KeyboardInputContext,
    handle_movement_event: &mut impl FnMut(
        PressedKeyEvent,
        &mut BufferState,
        &CursorRange,
        Option<f32>,
    ) -> Option<cursor::CursorMovementResult>,
) -> bool {
    if cursor.as_sorted_char_range().len() >= crate::app::domain::buffer::BULK_TEXT_BYTES / 4
        && matches!(
            key_event.key,
            egui::Key::Backspace | egui::Key::Delete | egui::Key::Enter
        )
    {
        let text = if key_event.key == egui::Key::Enter {
            buffer.document().preferred_line_ending_str().to_owned()
        } else {
            String::new()
        };
        buffer.queue_text_preparation(
            vec![(cursor.as_sorted_char_range(), text)],
            *cursor,
            None,
            PieceSource::Edit,
            Some(view.id),
        );
        return false;
    }
    if let Some(handled) =
        handle_non_movement_key_event(ui, key_event, buffer, view, cursor, context)
    {
        return handled;
    }

    let movement = handle_movement_event(key_event, buffer, cursor, view.cursor_horizontal_goal());
    apply_cursor_update(view, buffer, movement)
}

/// Keeps this frame's input for a frame that can apply it.
pub(in crate::app::ui::editor_content::native_editor) fn queue_input(
    ui: &egui::Ui,
    view: &mut EditorViewState,
) {
    let events = relevant_input_events(ui, view);
    view.deferred_editor_events = events.into_iter().map(|(event, _)| event).collect();
}

/// The events for the editor, each with the action of its keymap it is bound to.
fn relevant_input_events(
    ui: &egui::Ui,
    view: &mut EditorViewState,
) -> Vec<(egui::Event, Option<ShortcutAction>)> {
    // Move committed text out of egui's focused input stream. Cloning a large
    // paste here would consume the frame budget before preparation even starts.
    let mut raw = std::mem::take(&mut view.deferred_editor_events);
    raw.extend(ui.input_mut(|input| {
        let mut owned = Vec::new();
        let mut remaining = Vec::new();
        for event in std::mem::take(&mut input.events) {
            match event {
                egui::Event::Text(_)
                | egui::Event::Paste(_)
                | egui::Event::Copy
                | egui::Event::Cut
                | egui::Event::Ime(_) => owned.push(event),
                egui::Event::Key { pressed: true, .. } => {
                    owned.push(event.clone());
                    remaining.push(event);
                }
                _ => remaining.push(event),
            }
        }
        input.events = remaining;
        owned
    }));
    // Runtime keymap lookups take the same egui context lock, so run them only
    // after the input lock has been released.
    let with_action = |event: egui::Event| {
        let egui::Event::Key { key, modifiers, .. } = event else {
            return Some((event, None));
        };
        match key_owner(ui.ctx(), modifiers, key) {
            KeyOwner::App => None,
            KeyOwner::Editor(action) => Some((event, Some(action))),
            KeyOwner::Unbound => Some((event, None)),
        }
    };
    raw.into_iter().filter_map(with_action).collect()
}

fn relevant_input_event(event: egui::Event) -> Option<RelevantInputEvent> {
    match event {
        egui::Event::Text(text) | egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
            is_insertable_text(&text).then_some(RelevantInputEvent::Text(text))
        }
        egui::Event::Ime(egui::ImeEvent::Preedit {
            text,
            active_range_chars,
        }) => Some(RelevantInputEvent::ImePreedit {
            text,
            active_range_chars,
        }),
        egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => Some(RelevantInputEvent::Key(PressedKeyEvent { key, modifiers })),
        egui::Event::Copy => Some(RelevantInputEvent::Copy),
        egui::Event::Cut => Some(RelevantInputEvent::Cut),
        egui::Event::Paste(text) if !text.is_empty() => Some(RelevantInputEvent::Paste(text)),
        _ => None,
    }
}

fn is_insertable_text(text: &str) -> bool {
    !text.is_empty() && text != "\n" && text != "\r"
}

fn handle_non_movement_key_event(
    ui: &mut egui::Ui,
    key_event: PressedKeyEvent,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    cursor: &CursorRange,
    context: KeyboardInputContext,
) -> Option<bool> {
    if let Some(changed) = handle_text_key(key_event, buffer, view, cursor, context.indentation) {
        return Some(changed);
    }
    if let Some(changed) = handle_history_key(key_event, buffer, view) {
        return Some(changed);
    }
    if let Some(changed) = handle_insert_key(ui, key_event, buffer, view, cursor) {
        return Some(changed);
    }
    if let Some(changed) = handle_delete_key(key_event, buffer, view, cursor) {
        return Some(changed);
    }
    if key_event.key == egui::Key::A && key_event.modifiers.command {
        view.set_cursor_range_anchored(buffer, select_all_cursor(context.total_chars));
        return Some(false);
    }

    None
}

fn handle_text_key(
    key_event: PressedKeyEvent,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    cursor: &CursorRange,
    indentation: IndentationInput,
) -> Option<bool> {
    match key_event.key {
        egui::Key::Enter => {
            let line_ending = buffer.document().preferred_line_ending_str().to_owned();
            Some(insert_text(buffer, view, cursor, &line_ending))
        }
        egui::Key::Tab => Some(handle_tab_key(
            key_event.modifiers,
            buffer,
            view,
            cursor,
            indentation,
        )),
        _ => None,
    }
}

fn handle_tab_key(
    modifiers: egui::Modifiers,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    cursor: &CursorRange,
    indentation: IndentationInput,
) -> bool {
    if editing::indentation_needs_preparation(buffer, cursor) {
        let mut working = buffer.clone();
        let previous = *cursor;
        let outdent = modifiers.shift;
        buffer.queue_edit_transform(previous, view.id, true, !outdent, move || {
            working.document_mut().set_bulk_intake(true);
            working.document_mut().seal_history_group();
            let before = working.document().history_token();
            let next = if outdent {
                editing::apply_outdent(&mut working, &previous, indentation.width)
                    .unwrap_or(previous)
            } else {
                editing::apply_indent(
                    &mut working,
                    &previous,
                    indentation.style,
                    indentation.width,
                )
                .unwrap_or(previous)
            };
            let changes = reference_changes(&working, before);
            working.document_mut().set_bulk_intake(false);
            Ok((
                working.document().clone(),
                working.format.clone(),
                next,
                changes,
            ))
        });
        return false;
    }
    if !modifiers.shift {
        let Some(next_cursor) =
            editing::apply_indent(buffer, cursor, indentation.style, indentation.width)
        else {
            return false;
        };
        view.set_cursor_range_anchored(buffer, next_cursor);
        return true;
    }

    let Some(next_cursor) = editing::apply_outdent(buffer, cursor, indentation.width) else {
        return false;
    };
    view.set_cursor_range_anchored(buffer, next_cursor);
    true
}

fn handle_delete_key(
    key_event: PressedKeyEvent,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    cursor: &CursorRange,
) -> Option<bool> {
    let new_cursor = match key_event.key {
        egui::Key::Backspace => editing::apply_backspace(buffer, cursor, &key_event.modifiers),
        egui::Key::Delete => editing::apply_delete(buffer, cursor, &key_event.modifiers),
        _ => return None,
    };
    let Some(new_cursor) = new_cursor else {
        return Some(false);
    };
    view.set_cursor_range_anchored(buffer, new_cursor);
    Some(true)
}

fn handle_history_key(
    key_event: PressedKeyEvent,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
) -> Option<bool> {
    let undo = history_direction(key_event)?;
    if let Some(target) = buffer.document().history_step_target(undo)
        && buffer.document().history_needs_preparation(target)
    {
        buffer.queue_history_preparation(
            target,
            view.cursor_range.unwrap_or_default(),
            Some(view.id),
            crate::app::domain::buffer::TextHistoryEvent::Replay,
        );
        return Some(false);
    }
    let selection = if undo {
        buffer.undo_last_text_operation()
    } else {
        buffer.redo_last_text_operation()
    };
    Some(apply_history(view, buffer, selection))
}

fn history_direction(key_event: PressedKeyEvent) -> Option<bool> {
    if is_classic_undo_shortcut(key_event) {
        return Some(true);
    }
    if !key_event.modifiers.command || key_event.modifiers.shift || key_event.modifiers.alt {
        return None;
    }
    match key_event.key {
        egui::Key::Z => Some(true),
        egui::Key::Y => Some(false),
        _ => None,
    }
}

fn is_classic_undo_shortcut(key_event: PressedKeyEvent) -> bool {
    key_event.key == egui::Key::Backspace
        && key_event.modifiers.alt
        && !key_event.modifiers.ctrl
        && !key_event.modifiers.shift
}

fn handle_insert_key(
    ui: &mut egui::Ui,
    key_event: PressedKeyEvent,
    buffer: &mut BufferState,
    view: &EditorViewState,
    cursor: &CursorRange,
) -> Option<bool> {
    if key_event.key != egui::Key::Insert {
        return None;
    }
    if key_event.modifiers.ctrl && !key_event.modifiers.shift {
        if cursor.as_sorted_char_range().len() >= 64 * 1024 {
            queue_clipboard(ui, buffer, view, cursor, false);
        } else {
            copy_selection(ui, buffer, cursor);
        }
        return Some(false);
    }
    if key_event.modifiers.shift && !key_event.modifiers.ctrl {
        ui.ctx()
            .clone()
            .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        return Some(false);
    }
    None
}

fn insert_text(
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    cursor: &CursorRange,
    text: &str,
) -> bool {
    insert_text_with_source(buffer, view, cursor, text, PieceSource::Edit)
}

fn insert_text_with_source(
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    cursor: &CursorRange,
    text: &str,
    source: PieceSource,
) -> bool {
    view.ime_preedit = None;
    let Some(new_cursor) = editing::apply_text_insert_with_source(buffer, cursor, text, source)
    else {
        return false;
    };
    view.set_cursor_range_anchored(buffer, new_cursor);
    true
}

fn apply_history(
    view: &mut EditorViewState,
    buffer: &mut BufferState,
    selection: Option<CursorRange>,
) -> bool {
    if let Some(selection) = selection {
        view.set_cursor_range_anchored(buffer, selection);
        true
    } else {
        false
    }
}

fn copy_selection(ui: &mut egui::Ui, buffer: &BufferState, cursor: &CursorRange) {
    if !cursor.is_empty() {
        let (start, end) = cursor.sorted_indices();
        let Ok(_pin) = buffer.document().piece_tree().pin_range(start..end) else {
            return;
        };
        ui.copy_text(buffer.document().piece_tree().extract_range(start..end));
    }
}

fn apply_cursor_update(
    view: &mut EditorViewState,
    buffer: &mut BufferState,
    movement: Option<cursor::CursorMovementResult>,
) -> bool {
    if let Some(movement) = movement {
        view.set_cursor_range_anchored_with_horizontal_goal(
            buffer,
            movement.cursor,
            movement.preferred_cursor_x,
        );
    }

    false
}

fn reference_changes(
    buffer: &BufferState,
    before: crate::app::domain::buffer::HistoryToken,
) -> Vec<(std::ops::Range<usize>, usize)> {
    if before == buffer.document().history_token() {
        return Vec::new();
    }
    buffer
        .document()
        .history_entries()
        .last()
        .map_or_else(Vec::new, |entry| {
            entry
                .edits
                .iter()
                .map(|edit| {
                    let start = edit.start_char() as usize;
                    let removed = edit
                        .deleted_spans()
                        .iter()
                        .map(|span| span.char_len as usize)
                        .sum::<usize>();
                    let inserted = edit
                        .inserted_span()
                        .map_or_default(|span| span.char_len as usize);
                    (start..start + removed, inserted)
                })
                .collect()
        })
}
fn queue_clipboard(
    ui: &egui::Ui,
    buffer: &mut BufferState,
    view: &EditorViewState,
    cursor: &CursorRange,
    cut: bool,
) {
    let mut working = buffer.clone();
    let range = cursor.as_sorted_char_range();
    let previous = *cursor;
    let ctx = ui.ctx().clone();
    buffer.queue_edit_transform(previous, view.id, cut, false, move || {
        let mut text = String::new();
        for span in working
            .document()
            .piece_tree()
            .try_spans_for_range(range.clone())
        {
            text.push_str(&span?.text);
        }
        let before = working.document().history_token();
        let next = if cut {
            let next = CursorRange::one(super::super::CharCursor::new(range.start));
            working
                .document_mut()
                .replace_char_ranges_with_source(
                    &[(range, String::new())],
                    previous,
                    next,
                    PieceSource::Cut,
                )
                .map_err(|_| std::io::Error::other("Cut text became unreadable"))?;
            next
        } else {
            previous
        };
        let changes = reference_changes(&working, before);
        ctx.copy_text(text);
        Ok((
            working.document().clone(),
            working.format.clone(),
            next,
            changes,
        ))
    });
}

#[cfg(test)]
mod tests {
    use super::{
        PressedKeyEvent, RelevantInputEvent, is_classic_undo_shortcut, relevant_input_event,
        relevant_input_events,
    };
    use crate::app::platform::PlatformProfile;
    use crate::app::services::settings_store::ShortcutSettings;
    use eframe::egui;
    use std::assert_matches;

    #[test]
    fn ime_preedit_event_is_kept_separate_from_committed_text() {
        let event = egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "kana".to_owned(),
            active_range_chars: Some(1..3),
        });

        assert_matches!(
            relevant_input_event(event),
            Some(RelevantInputEvent::ImePreedit { text, active_range_chars })
                if text == "kana" && active_range_chars == Some(1..3)
        );
    }

    #[test]
    fn ime_commit_event_becomes_insertable_text() {
        let event = egui::Event::Ime(egui::ImeEvent::Commit("かな".to_owned()));

        assert_matches!(
            relevant_input_event(event),
            Some(RelevantInputEvent::Text(text)) if text == "かな"
        );
    }

    #[test]
    fn alt_backspace_is_classic_undo_without_extra_modifiers() {
        assert!(is_classic_undo_shortcut(PressedKeyEvent {
            key: egui::Key::Backspace,
            modifiers: egui::Modifiers::ALT,
        }));
        assert!(!is_classic_undo_shortcut(PressedKeyEvent {
            key: egui::Key::Backspace,
            modifiers: egui::Modifiers::ALT | egui::Modifiers::SHIFT,
        }));
    }

    #[test]
    fn key_events_remain_available_for_runtime_keymap_filtering() {
        let event = egui::Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        };

        assert_matches!(
            relevant_input_event(event),
            Some(RelevantInputEvent::Key(_))
        );
    }

    #[test]
    fn runtime_app_shortcuts_are_filtered_after_releasing_the_input_lock() {
        let ctx = egui::Context::default();
        crate::app::shortcut_tooltips::sync_context(
            &ctx,
            PlatformProfile::LinuxGeneric,
            &ShortcutSettings::default(),
        );
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::F,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            }],
            ..Default::default()
        };

        let mut events = None;
        let mut view = crate::app::domain::EditorViewState::new(1);
        let mut output = ctx.run_ui(input, |ui| {
            events = Some(relevant_input_events(ui, &mut view));
        });
        output.textures_delta.clear();

        assert!(events.is_some_and(|events| events.is_empty()));
    }
    #[test]
    fn indentation_of_a_long_prefix_or_many_short_lines_prepares_before_mutation() {
        use crate::app::domain::{BufferState, CharCursor, CursorRange, EditorViewState};
        for multiline in [false, true] {
            let text = if multiline {
                "x\n".repeat(300)
            } else {
                "x".repeat(80 * 1024)
            };
            let mut buffer = BufferState::new("indent".into(), text.clone(), None);
            let mut view = EditorViewState::new(buffer.id);
            let cursor = if multiline {
                CursorRange {
                    primary: CharCursor::new(text.len()),
                    secondary: CharCursor::new(0),
                }
            } else {
                CursorRange::one(CharCursor::new(text.len()))
            };
            assert!(!super::handle_tab_key(
                egui::Modifiers::NONE,
                &mut buffer,
                &mut view,
                &cursor,
                super::IndentationInput {
                    style: crate::app::services::settings_store::IndentationStyle::Spaces,
                    width: 4,
                }
            ));
            assert!(buffer.is_preparing_text());
            assert_eq!(buffer.text(), text);
            let prepared = buffer.take_text_preparation().unwrap().prepare().unwrap();
            assert!(buffer.install_prepared_text(prepared).is_ok());
            assert_eq!(
                buffer.text(),
                if multiline {
                    "    x\n".repeat(300)
                } else {
                    format!("{text}    ")
                }
            );
        }
    }
}
