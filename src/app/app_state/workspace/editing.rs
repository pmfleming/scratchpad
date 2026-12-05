use super::super::markdown_fences::MarkdownFenceIndexes;
use super::super::{ScratchpadApp, StatusDomain};
use crate::app::domain::markdown::{TableCommand, TableCommandSet};
use crate::app::domain::{BufferState, CursorRevealMode, EditorViewState};
use crate::app::ui::editor_content::native_editor::{
    CharCursor, CursorRange, MenuTableEdit, MenuTableOutcome, apply_table_command,
    cut_selected_text, delete_selected_text, select_all_cursor, selected_text,
    table_commands_at_caret, table_edit_from_menu,
};

#[cfg(test)]
mod tests;

pub(crate) fn toggle_active_buffer_reading_order(app: &mut ScratchpadApp) {
    if let Some(tab) = app.tab_manager.active_tab_mut()
        && let Some(buffer_id) = tab.layout.active_view().map(|view| view.buffer_id)
    {
        if let Some(buffer) = tab.buffer_by_id_mut(buffer_id) {
            buffer.right_to_left_reading_order = !buffer.right_to_left_reading_order;
        }
        for view in &mut tab.layout.views {
            if view.buffer_id == buffer_id {
                view.layout_cache.clear();
            }
        }
        app.tab_manager.mark_session_dirty();
    }
}

pub(crate) fn toggle_active_buffer_control_chars(app: &mut ScratchpadApp) {
    if let Some(tab) = app.tab_manager.active_tab_mut()
        && let Some(buffer_id) = tab.layout.active_view().map(|view| view.buffer_id)
    {
        if let Some(buffer) = tab.buffer_by_id_mut(buffer_id) {
            buffer.show_control_chars = !buffer.show_control_chars;
        }
        app.tab_manager.mark_session_dirty();
    }
}

pub(crate) fn active_buffer_transaction_label(app: &ScratchpadApp) -> Option<String> {
    app.tab_manager.active_tab().map(|tab| {
        tab.active_buffer().path.as_ref().map_or_else(
            || tab.active_buffer().name.clone(),
            |path| path.display().to_string(),
        )
    })
}

pub(crate) fn active_buffer_can_undo_text_operation(app: &ScratchpadApp) -> bool {
    app.tab_manager
        .active_tab()
        .is_some_and(|tab| tab.active_buffer().document().operation_undo_depth() > 0)
}

pub(crate) fn active_buffer_can_redo_text_operation(app: &ScratchpadApp) -> bool {
    app.tab_manager
        .active_tab()
        .is_some_and(|tab| tab.active_buffer().document().operation_redo_depth() > 0)
}

pub(crate) fn undo_active_buffer_text_operation(app: &mut ScratchpadApp) -> bool {
    apply_active_buffer_text_operation(app, true)
}

pub(crate) fn redo_active_buffer_text_operation(app: &mut ScratchpadApp) -> bool {
    apply_active_buffer_text_operation(app, false)
}

pub(crate) fn select_all_in_active_view(app: &mut ScratchpadApp) -> bool {
    let active_tab_index = app.tab_manager.active_tab_index;
    let (total_chars, active_view_id) = match app.tab_manager.active_tab() {
        Some(tab) => (
            tab.active_buffer().current_file_length().chars,
            tab.layout.active_view_id,
        ),
        None => return false,
    };
    let selection = select_all_cursor(total_chars);

    let tab = &mut app.tab_manager.tabs.as_mut_slice()[active_tab_index];
    let Some((buffer, view)) = tab.buffer_and_view_mut(active_view_id) else {
        return false;
    };
    view.set_cursor_range_anchored(buffer, selection);
    view.set_pending_cursor_range_anchored(buffer, selection);
    view.request_cursor_reveal(CursorRevealMode::Center);
    tab.active_buffer_mut().active_selection =
        (!selection.is_empty()).then_some(selection.as_sorted_char_range());
    true
}

pub(crate) fn copy_selected_text_in_active_view(app: &ScratchpadApp) -> Option<String> {
    let tab = app.tab_manager.active_tab()?;
    let view = tab.layout.active_view()?;
    let buffer = tab.buffer_for_view(view.id)?;
    selected_text(buffer, view.cursor_range?)
}

pub(crate) fn cut_selected_text_in_active_view(app: &mut ScratchpadApp) -> Option<String> {
    let active_tab_index = app.tab_manager.active_tab_index;
    let active_view_id = app.tab_manager.active_tab()?.layout.active_view_id;
    let (next_selection, selected_text) =
        cut_active_view_selection(app, active_tab_index, active_view_id)?;

    finish_active_view_edit(app, active_tab_index, next_selection);
    Some(selected_text)
}

pub(crate) fn delete_selected_text_in_active_view(app: &mut ScratchpadApp) -> bool {
    let active_tab_index = app.tab_manager.active_tab_index;
    let active_view_id = match app.tab_manager.active_tab() {
        Some(tab) => tab.layout.active_view_id,
        None => return false,
    };
    let Some(next_selection) = delete_active_view_selection(app, active_tab_index, active_view_id)
    else {
        return false;
    };

    finish_active_view_edit(app, active_tab_index, next_selection);
    true
}

pub(crate) fn insert_text_in_active_view(app: &mut ScratchpadApp, text: &str) -> bool {
    let active_tab_index = app.tab_manager.active_tab_index;
    let active_view_id = match app.tab_manager.active_tab() {
        Some(tab) => tab.layout.active_view_id,
        None => return false,
    };
    if text.len() >= crate::app::domain::buffer::BULK_TEXT_BYTES {
        let tab = &mut app.tab_manager.tabs.as_mut_slice()[active_tab_index];
        let Some((buffer, view)) = tab.buffer_and_view_mut(active_view_id) else {
            return false;
        };
        let selection = view.cursor_range.unwrap_or_else(|| {
            CursorRange::one(CharCursor::new(buffer.current_file_length().chars))
        });
        let queued = buffer.queue_text_preparation(
            vec![(selection.as_sorted_char_range(), text.to_owned())],
            selection,
            None,
            crate::app::domain::PieceSource::Paste,
            Some(active_view_id),
        );
        if queued {
            app.queue_text_preparations();
        }
        return queued;
    }
    let next_selection = {
        let registry = &mut app.state.background_io.markdown_fences;
        let tab = &mut app.tab_manager.tabs.as_mut_slice()[active_tab_index];
        let Some((buffer, view)) = tab.buffer_and_view_mut(active_view_id) else {
            return false;
        };
        let next = match menu_table_edit(registry, buffer, view, MenuTableEdit::Insert(text)) {
            MenuTableOutcome::Plain => insert_plain_text(buffer, view, text),
            MenuTableOutcome::Refused => None,
            MenuTableOutcome::Applied { .. } => view.cursor_range,
        };
        let Some(next_selection) = next else {
            return false;
        };
        view.set_cursor_range_anchored(buffer, next_selection);
        view.set_pending_cursor_range_anchored(buffer, next_selection);
        view.request_cursor_reveal(CursorRevealMode::KeepVisible);
        buffer.active_selection = None;
        next_selection
    };

    finish_active_view_edit(app, active_tab_index, next_selection);
    true
}

/// Replaces the view's selection (or inserts at the end without one) with
/// `text` as one undo step; the selection after it, or `None` if refused.
fn insert_plain_text(
    buffer: &mut BufferState,
    view: &EditorViewState,
    text: &str,
) -> Option<CursorRange> {
    let total_chars = buffer.current_file_length().chars;
    let current_selection = view
        .cursor_range
        .unwrap_or_else(|| CursorRange::one(CharCursor::new(total_chars)));
    let (start, end) = current_selection.sorted_indices();
    let next_selection = CursorRange::one(CharCursor::new(start + text.chars().count()));
    let replacements = [(start..end, text.to_owned())];
    buffer
        .replace_char_ranges_with_undo(&replacements, current_selection, next_selection)
        .ok()
        .map(|()| next_selection)
}

/// Table rules for an edit the context menu makes in a document with
/// Markdown on (a selection inside one grid cell); `Plain` otherwise.
fn menu_table_edit(
    registry: &mut MarkdownFenceIndexes,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    edit: MenuTableEdit<'_>,
) -> MenuTableOutcome {
    if !buffer.markdown {
        return MenuTableOutcome::Plain;
    }
    match registry.get_mut(buffer.id) {
        Some(fences) => table_edit_from_menu(buffer, view, fences, edit),
        None => MenuTableOutcome::Plain,
    }
}

/// The row and column commands available at the active view's caret, or
/// `None` when it is not in a grid table (always `None` with Markdown off,
/// which costs one flag check).
pub(crate) fn table_commands_in_active_view(app: &mut ScratchpadApp) -> Option<TableCommandSet> {
    let registry = &mut app.state.background_io.markdown_fences;
    let tab = app.tab_manager.active_tab_mut()?;
    let view_id = tab.layout.active_view_id;
    let (buffer, view) = tab.buffer_and_view_mut(view_id)?;
    if !buffer.markdown {
        return None;
    }
    let fences = registry.get_mut(buffer.id)?;
    table_commands_at_caret(buffer, view, fences)
}

/// Applies a row or column command to the grid table at the active view's
/// caret, as one undo step. False, with nothing changed, if it is not
/// available there.
pub(crate) fn apply_table_command_in_active_view(
    app: &mut ScratchpadApp,
    command: TableCommand,
) -> bool {
    let active_tab_index = app.tab_manager.active_tab_index;
    let next_selection = {
        let registry = &mut app.state.background_io.markdown_fences;
        let tab = &mut app.tab_manager.tabs.as_mut_slice()[active_tab_index];
        let view_id = tab.layout.active_view_id;
        let Some((buffer, view)) = tab.buffer_and_view_mut(view_id) else {
            return false;
        };
        let Some(fences) = registry.get_mut(buffer.id).filter(|_| buffer.markdown) else {
            return false;
        };
        if !apply_table_command(buffer, view, fences, command) {
            return false;
        }
        let Some(next_selection) = view.cursor_range else {
            return false;
        };
        view.set_pending_cursor_range_anchored(buffer, next_selection);
        view.request_cursor_reveal(CursorRevealMode::KeepVisible);
        buffer.active_selection = None;
        next_selection
    };
    finish_active_view_edit(app, active_tab_index, next_selection);
    true
}

fn cut_active_view_selection(
    app: &mut ScratchpadApp,
    active_tab_index: usize,
    active_view_id: crate::app::domain::ViewId,
) -> Option<(
    crate::app::ui::editor_content::native_editor::CursorRange,
    String,
)> {
    let registry = &mut app.state.background_io.markdown_fences;
    let tab = &mut app.tab_manager.tabs.as_mut_slice()[active_tab_index];
    let (buffer, view) = tab.buffer_and_view_mut(active_view_id)?;
    let current_selection = view.cursor_range?;
    let (next_selection, selected_text) =
        match menu_table_edit(registry, buffer, view, MenuTableEdit::Cut) {
            MenuTableOutcome::Applied { cut } => (view.cursor_range?, cut.unwrap_or_default()),
            MenuTableOutcome::Refused => return None,
            MenuTableOutcome::Plain => cut_selected_text(buffer, current_selection)?,
        };
    view.set_cursor_range_anchored(buffer, next_selection);
    view.set_pending_cursor_range_anchored(buffer, next_selection);
    view.request_cursor_reveal(CursorRevealMode::KeepVisible);
    buffer.active_selection = None;
    Some((next_selection, selected_text))
}

fn delete_active_view_selection(
    app: &mut ScratchpadApp,
    active_tab_index: usize,
    active_view_id: crate::app::domain::ViewId,
) -> Option<crate::app::ui::editor_content::native_editor::CursorRange> {
    let registry = &mut app.state.background_io.markdown_fences;
    let tab = &mut app.tab_manager.tabs.as_mut_slice()[active_tab_index];
    let (buffer, view) = tab.buffer_and_view_mut(active_view_id)?;
    let current_selection = view.cursor_range?;
    let next_selection = match menu_table_edit(registry, buffer, view, MenuTableEdit::Delete) {
        MenuTableOutcome::Applied { .. } => view.cursor_range?,
        MenuTableOutcome::Refused => return None,
        MenuTableOutcome::Plain => delete_selected_text(buffer, current_selection)?,
    };
    view.set_cursor_range_anchored(buffer, next_selection);
    view.set_pending_cursor_range_anchored(buffer, next_selection);
    view.request_cursor_reveal(CursorRevealMode::KeepVisible);
    buffer.active_selection = None;
    Some(next_selection)
}

/// Every text edit must invalidate derived state before advancing the search selection.
fn finish_active_view_edit(app: &mut ScratchpadApp, tab_index: usize, selection: CursorRange) {
    super::mutation::finalize_active_buffer_text_mutation(app, tab_index);
    crate::app::app_state::search_runtime::refresh_search_state(app);
    crate::app::app_state::search_visual::select_next_active_buffer_match_from(
        app,
        selection.primary.index,
    );
}

fn apply_active_buffer_text_operation(app: &mut ScratchpadApp, undo: bool) -> bool {
    let active_tab_index = app.tab_manager.active_tab_index;
    let Some(active_buffer_label) = active_buffer_transaction_label(app) else {
        return false;
    };

    let selection = {
        let tab = &mut app.tab_manager.tabs.as_mut_slice()[active_tab_index];
        let Some(selection) = ({
            let buffer = &mut tab.buffers.buffer;
            if undo {
                buffer.undo_last_text_operation()
            } else {
                buffer.redo_last_text_operation()
            }
        }) else {
            return false;
        };

        let active_view_id = tab.layout.active_view_id;
        if let Some((buffer, view)) = tab.buffer_and_view_mut(active_view_id) {
            view.set_cursor_range_anchored(buffer, selection);
            view.set_pending_cursor_range_anchored(buffer, selection);
            view.request_cursor_reveal(CursorRevealMode::Center);
        }
        selection
    };

    finish_active_view_edit(app, active_tab_index, selection);
    let action = if undo { "Undid" } else { "Redid" };
    app.state.status.set_info_status_in_domain(
        StatusDomain::History,
        format!("{action} last text operation in {active_buffer_label}."),
    );
    true
}
