//! What the answers to the closing prompts do, now or once a file is saved.
use super::super::{AppCommand, WorkspaceCommand, handle_command};
use super::{activate_pending_view_command, perform_close_view};
use crate::app::app_state::{
    CloseAfterSave, ScratchpadApp, settings_controller, workspace, workspace_controller,
};
use crate::app::domain::{BufferId, BufferState, PendingAction, ViewId};

/// Clears `prompt` and does the close it asked for. A save conflict only
/// clears; its resolution already ran.
pub(crate) fn finish_prompt(app: &mut ScratchpadApp, prompt: PendingAction) {
    workspace::set_pending_action(app, None);
    match prompt {
        PendingAction::CloseTab(index) => close_tab(app, index),
        PendingAction::CloseView { tab_index, view_id } => {
            if activate_pending_view_command(app, tab_index, view_id) {
                close_view_or_tab(app, view_id);
            }
        }
        PendingAction::SaveConflict { .. } => {}
    }
}

fn close_tab(app: &mut ScratchpadApp, index: usize) {
    let close = WorkspaceCommand::CloseTab { index };
    handle_command(app, AppCommand::Workspace(close));
}

/// Closes `view`, and its tab with it if it is the only one there.
fn close_view_or_tab(app: &mut ScratchpadApp, view: ViewId) {
    let mut tabs = app.tab_manager.tabs.iter();
    match tabs.position(|tab| tab.layout.contains_view(view)) {
        Some(index) if app.tab_manager.tabs[index].layout.leaf_count() == 1 => {
            close_tab(app, index);
        }
        Some(_) => perform_close_view(app, view),
        None => {}
    }
}

/// Clears `prompt`, which the save of `buffer_id` answers. What it asked to
/// close closes when the file is written, and stays if that fails.
pub(crate) fn finish_prompt_after_save(
    app: &mut ScratchpadApp,
    prompt: PendingAction,
    buffer_id: BufferId,
) {
    workspace::set_pending_action(app, None);
    let close = match prompt {
        PendingAction::CloseTab(index) => {
            let tab = app.tab_manager.tabs.get(index);
            tab.map(|tab| CloseAfterSave::Tab(tab.layout_id))
        }
        PendingAction::CloseView { view_id, .. } => Some(CloseAfterSave::View(view_id)),
        PendingAction::SaveConflict { .. } => None,
    };
    if let Some(close) = close {
        app.state.background_io.close_after_save(buffer_id, close);
    }
}

/// Closes what a prompt asked to close, now that its document is saved. Asks
/// about the other documents of the tab that have changes.
pub(crate) fn close_after_save(app: &mut ScratchpadApp, close: CloseAfterSave) {
    match close {
        CloseAfterSave::View(view) => close_view_or_tab(app, view),
        CloseAfterSave::Tab(layout) => {
            let mut tabs = app.tab_manager.tabs.iter();
            let Some(index) = tabs.position(|tab| tab.layout_id == layout) else {
                return;
            };
            if next_unsaved(app, index).is_none() {
                close_tab(app, index);
            } else if workspace::pending_action(app).is_none() {
                workspace::set_pending_action(app, Some(PendingAction::CloseTab(index)));
            }
        }
    }
}

/// The document to ask about before tab `index` closes: one with changes that
/// were not given up, the active one first.
pub(crate) fn next_unsaved(app: &ScratchpadApp, index: usize) -> Option<BufferId> {
    let tab = app.tab_manager.tabs.get(index)?;
    let discarded = &app.state.discarded_on_close;
    let is_unsaved = |buffer: &&BufferState| {
        let now = (buffer.id, buffer.document().revision_key());
        buffer.is_dirty && !discarded.contains(&now)
    };
    let views = tab.ordered_view_ids_in_layout_order();
    let shown = views.iter().filter_map(|&view| tab.buffer_for_view(view));
    let mut documents = std::iter::once(tab.active_buffer()).chain(shown);
    documents.find(is_unsaved).map(|buffer| buffer.id)
}

/// Gives up the changes that `buffer_id` has now, should its tab close.
pub(crate) fn discard_on_close(app: &mut ScratchpadApp, buffer_id: BufferId) {
    if let Some(buffer) = app.tab_manager.buffer_by_id(buffer_id) {
        let revision = buffer.document().revision_key();
        app.state.discarded_on_close.push((buffer_id, revision));
    }
}

/// After a save dialog closes: remembers the chosen folder, finishes the prompt
/// about `buffer_id` if its save queued and it is still on screen, and resumes
/// a waiting Save All.
pub(crate) fn finish_save_dialog(
    app: &mut ScratchpadApp,
    chosen: Option<&std::path::Path>,
    buffer_id: BufferId,
    answered_prompt: Option<PendingAction>,
) {
    if let Some(path) = chosen {
        settings_controller::remember_save_folder(app, path);
    }
    if let Some(prompt) =
        answered_prompt.filter(|prompt| workspace::pending_action(app) == Some(*prompt))
    {
        finish_prompt_after_save(app, prompt, buffer_id);
    }
    let remaining = std::mem::take(&mut app.state.save_all_remaining);
    if !remaining.is_empty() {
        workspace_controller::save_views(app, remaining);
    }
}
