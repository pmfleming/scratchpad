use super::super::markdown_fences::MarkdownFenceIndexes;
use super::super::{ScratchpadApp, StatusDomain};
use crate::app::domain::markdown::{DocumentFences, TableCommand, TableCommandSet};
use crate::app::domain::{BufferState, CursorRevealMode, EditorViewState};
use crate::app::ui::editor_content::native_editor::{
    CharCursor, CursorRange, MenuTableEdit, MenuTableOutcome, apply_table_command, can_make_table,
    cut_selected_text, delete_selected_text, make_plain_text_at_caret, make_table_at_caret,
    select_all_cursor, selected_text, shown_table_at_caret, table_commands_at_caret,
    table_edit_from_menu,
};

#[cfg(test)]
mod tests;

pub(crate) fn toggle_active_buffer_reading_order(app: &mut ScratchpadApp) {
    if let Some(tab) = app.active_tab_to_change()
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
    if let Some(tab) = app.active_tab_to_change()
        && let Some(buffer_id) = tab.layout.active_view().map(|view| view.buffer_id)
    {
        if let Some(buffer) = tab.buffer_by_id_mut(buffer_id) {
            buffer.show_control_chars = !buffer.show_control_chars;
        }
        app.tab_manager.mark_session_dirty();
    }
}

/// Shows the active tab's text as a column of a readable width, or as wide as
/// its panes again.
pub(crate) fn toggle_active_tab_reading_width(app: &mut ScratchpadApp) {
    if !app.state.app_settings.word_wrap() {
        app.state.status.set_warning_status_in_domain(
            crate::app::app_state::StatusDomain::Layout,
            "Reading width needs word wrap, which is off in Settings.",
        );
        return;
    }
    if let Some(tab) = app.active_tab_to_change() {
        let reading_width = !tab.layout.reading_width();
        tab.layout.set_reading_width(reading_width);
        app.tab_manager.mark_session_dirty();
    }
}

pub(crate) fn active_buffer_transaction_label(app: &ScratchpadApp) -> Option<String> {
    app.tab_manager
        .active_tab()
        .map(|tab| tab.active_buffer().path_or_name())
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
    let (total_chars, active_view_id) = match app.active_tab_to_change() {
        Some(tab) => (
            tab.active_buffer().current_file_length().chars,
            tab.layout.active_view_id,
        ),
        None => return false,
    };
    let selection = select_all_cursor(total_chars);

    let active_tab_index = app.tab_manager.active_tab_index;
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

/// What became of text the menu inserts.
enum MenuInsert {
    /// Written; the selection after it.
    Applied(CursorRange),
    /// Queued for the preparation worker.
    Queued,
    Refused,
}

/// Inserts `text` at the active view's selection. Table rules come first, so
/// text for a grid cell is written (or queued) as cell text, never queued as
/// plain text, whatever its size.
pub(crate) fn insert_text_in_active_view(app: &mut ScratchpadApp, text: &str) -> bool {
    let active_view_id = match app.active_tab_to_change() {
        Some(tab) => tab.layout.active_view_id,
        None => return false,
    };
    let active_tab_index = app.tab_manager.active_tab_index;
    let inserted = {
        let registry = &mut app.state.background_io.markdown_fences;
        let tab = &mut app.tab_manager.tabs.as_mut_slice()[active_tab_index];
        let Some((buffer, view)) = tab.buffer_and_view_mut(active_view_id) else {
            return false;
        };
        let was_preparing = buffer.is_preparing_text();
        let inserted = match menu_table_edit(registry, buffer, view, MenuTableEdit::Insert(text)) {
            MenuTableOutcome::Plain
                if text.len() >= crate::app::domain::buffer::BULK_TEXT_BYTES =>
            {
                queue_plain_insert(buffer, view, text)
            }
            MenuTableOutcome::Plain => insert_plain_text(buffer, view, text)
                .map_or(MenuInsert::Refused, MenuInsert::Applied),
            // A cell rule queues text too large to write here.
            MenuTableOutcome::Refused if !was_preparing && buffer.is_preparing_text() => {
                MenuInsert::Queued
            }
            MenuTableOutcome::Refused => MenuInsert::Refused,
            MenuTableOutcome::Applied { .. } => view
                .cursor_range
                .map_or(MenuInsert::Refused, MenuInsert::Applied),
        };
        if let MenuInsert::Applied(next_selection) = inserted {
            view.set_cursor_range_anchored(buffer, next_selection);
            view.set_pending_cursor_range_anchored(buffer, next_selection);
            view.request_cursor_reveal(CursorRevealMode::KeepVisible);
            buffer.active_selection = None;
        }
        inserted
    };
    match inserted {
        MenuInsert::Applied(next_selection) => {
            finish_active_view_edit(app, active_tab_index, next_selection);
            true
        }
        MenuInsert::Queued => {
            app.queue_text_preparations();
            true
        }
        MenuInsert::Refused => false,
    }
}

/// Queues `text` for the view's selection (or the end without one) on the
/// preparation worker, as a large paste.
fn queue_plain_insert(buffer: &mut BufferState, view: &EditorViewState, text: &str) -> MenuInsert {
    let selection = view
        .cursor_range
        .unwrap_or_else(|| CursorRange::one(CharCursor::new(buffer.current_file_length().chars)));
    let queued = buffer.queue_text_preparation(
        vec![(selection.as_sorted_char_range(), text.to_owned())],
        selection,
        None,
        crate::app::domain::PieceSource::Paste,
        Some(view.id),
    );
    if queued {
        MenuInsert::Queued
    } else {
        MenuInsert::Refused
    }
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

/// Runs `act` on the active view of a file with Markdown on; `None` with
/// Markdown off (which costs one flag check).
fn in_active_markdown_view<R>(
    app: &mut ScratchpadApp,
    act: impl FnOnce(&mut BufferState, &mut EditorViewState, &mut DocumentFences) -> R,
) -> Option<R> {
    let registry = &mut app.state.background_io.markdown_fences;
    let tab = app.tab_manager.active_tab_mut()?;
    let view_id = tab.layout.active_view_id;
    let (buffer, view) = tab.buffer_and_view_mut(view_id)?;
    if !buffer.markdown {
        return None;
    }
    let fences = registry.get_mut(buffer.id)?;
    Some(act(buffer, view, fences))
}

/// The row and column commands available at the active view's caret, or
/// `None` when it is not in a grid table (always `None` with Markdown off).
pub(crate) fn table_commands_in_active_view(app: &mut ScratchpadApp) -> Option<TableCommandSet> {
    in_active_markdown_view(app, |buffer, view, fences| {
        table_commands_at_caret(buffer, view, fences)
    })?
}

/// How the table at the active view's caret is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TableShown {
    /// Wrapped to the view.
    pub(crate) wraps: bool,
    /// The caret's column has a width the user set.
    pub(crate) column_set: bool,
    /// Some column has.
    pub(crate) any_set: bool,
}

/// A change to how a table is shown; none of them changes text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TableShownChange {
    Wrap(bool),
    /// Makes the caret's column as wide as its text again.
    ResetColumn,
    ResetColumns,
}

/// How the table at the active view's caret is shown; `None` when it is in no
/// table (always `None` with Markdown off).
pub(crate) fn table_shown_in_active_view(app: &mut ScratchpadApp) -> Option<TableShown> {
    in_active_markdown_view(app, |buffer, view, fences| {
        let (table, column) = shown_table_at_caret(buffer, view, fences)?;
        let line = table.first_line();
        let mut grids = view.drawn_grids.iter().flat_map(|(_, parts)| &parts.tables);
        let drawn = grids.rfind(|grid| grid.first_line == line);
        let view = fences.views().get(line);
        // One that is drawn as no grid is not wrapped, unless it is to be.
        let chosen = view.is_some_and(|view| view.wrap() == Some(true));
        let wraps = drawn.map_or(chosen, |grid| grid.wraps);
        let widths = view.map_or(&[][..], |view| view.widths(table.columns()));
        Some(TableShown {
            wraps,
            column_set: widths.get(column).is_some_and(Option::is_some),
            any_set: widths.iter().any(Option::is_some),
        })
    })?
}

/// Changes how the table at the active view's caret is shown, in every view
/// of the file. The text, its undo history and the caret stay as they are.
pub(crate) fn show_table_in_active_view(app: &mut ScratchpadApp, change: TableShownChange) {
    in_active_markdown_view(app, |buffer, view, fences| {
        let Some((table, column)) = shown_table_at_caret(buffer, view, fences) else {
            return;
        };
        let (line, columns) = (table.first_line(), table.columns());
        let views = fences.views_mut();
        match change {
            TableShownChange::Wrap(wrap) => views.set_wrap(line, wrap),
            TableShownChange::ResetColumn => views.set_widths(line, columns, [(column, None)]),
            TableShownChange::ResetColumns => views.reset_widths(line),
        }
    });
    app.tab_manager.mark_session_dirty();
}

/// Whether the lines at the active view's caret or selection can be made a
/// table; `None` when they hold no pipe (always `None` with Markdown off).
pub(crate) fn can_make_table_in_active_view(app: &mut ScratchpadApp) -> Option<bool> {
    in_active_markdown_view(app, |buffer, view, fences| {
        can_make_table(buffer, view, fences)
    })?
}

/// Applies a row or column command to the grid table at the active view's
/// caret, as one undo step. False, with nothing changed, if it is not
/// available there.
pub(crate) fn apply_table_command_in_active_view(
    app: &mut ScratchpadApp,
    command: TableCommand,
) -> bool {
    edit_table_in_active_view(app, |buffer, view, fences| {
        apply_table_command(buffer, view, fences, command)
    })
}

/// Makes the lines at the active view's caret or selection a table, as one
/// undo step. False, with nothing changed, if they cannot become one.
pub(crate) fn make_table_in_active_view(app: &mut ScratchpadApp) -> bool {
    edit_table_in_active_view(app, make_table_at_caret)
}

/// Makes the grid table at the active view's caret plain text, as one undo
/// step. False, with nothing changed, if the caret is in none.
pub(crate) fn make_plain_text_in_active_view(app: &mut ScratchpadApp) -> bool {
    edit_table_in_active_view(app, make_plain_text_at_caret)
}

/// Runs `edit` on the active view and, if it changed the text, reveals the
/// caret it left and ends the edit.
fn edit_table_in_active_view(
    app: &mut ScratchpadApp,
    edit: impl FnOnce(&mut BufferState, &mut EditorViewState, &mut DocumentFences) -> bool,
) -> bool {
    let active_tab_index = app.tab_manager.active_tab_index;
    let next_selection = in_active_markdown_view(app, |buffer, view, fences| {
        if !edit(buffer, view, fences) {
            return None;
        }
        let next_selection = view.cursor_range?;
        view.set_pending_cursor_range_anchored(buffer, next_selection);
        view.request_cursor_reveal(CursorRevealMode::KeepVisible);
        buffer.active_selection = None;
        Some(next_selection)
    });
    let Some(next_selection) = next_selection.flatten() else {
        return false;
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
    place_caret_after_selection_edit(buffer, view, next_selection);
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
    place_caret_after_selection_edit(buffer, view, next_selection);
    Some(next_selection)
}

/// Puts the caret where a cut or delete left it, keeps it in view and ends
/// the buffer's active selection.
fn place_caret_after_selection_edit(
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    selection: CursorRange,
) {
    view.set_cursor_range_anchored(buffer, selection);
    view.set_pending_cursor_range_anchored(buffer, selection);
    view.request_cursor_reveal(CursorRevealMode::KeepVisible);
    buffer.active_selection = None;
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
    let _ = app.active_tab_to_change();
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
