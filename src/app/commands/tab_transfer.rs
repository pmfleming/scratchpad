use crate::app::app_state::{ScratchpadApp, workspace};
use crate::app::domain::tab::summary;
use crate::app::domain::{SplitAxis, ViewId, WorkspaceTab};

pub(super) fn combine_tab_into_tab_command(
    app: &mut ScratchpadApp,
    source_index: usize,
    target_index: usize,
) {
    let tab_count = app.tab_manager.tabs.len();
    if source_index != target_index && source_index < tab_count && target_index < tab_count {
        combine_tabs(app, &[source_index], target_index);
    }
}

pub(super) fn combine_tabs_into_tab_command(
    app: &mut ScratchpadApp,
    mut source_indices: Vec<usize>,
    target_index: usize,
) {
    let tab_count = app.tab_manager.tabs.len();
    source_indices.sort_unstable();
    source_indices.dedup();
    source_indices.retain(|index| *index != target_index);
    // Sorted, so the last index is the largest; an empty list combines nothing.
    if source_indices.last().is_none_or(|last| *last >= tab_count) || target_index >= tab_count {
        return;
    }
    if combine_tabs(app, &source_indices, target_index) {
        workspace::request_session_persist(app);
    }
}

/// Moves the files and views of the tabs at `sources` (ascending, without
/// `target_index`) into the tab at `target_index`: all of them, or, when one
/// cannot be loaded or placed, none, leaving every tab as it was.
fn combine_tabs(app: &mut ScratchpadApp, sources: &[usize], target_index: usize) -> bool {
    let active = app.tab_manager.active_tab_index;
    if sources.contains(&active) || target_index == active {
        app.reload_settings_before_workspace_change();
    }
    let mut participants = sources.to_vec();
    participants.push(target_index);
    // A combined tab is either loaded or not, so its parts are loaded first.
    if !app.load_tabs(&participants) || !all_can_be_combined(app, &participants) {
        return false;
    }

    let combined_index = target_index - sources.partition_point(|index| *index < target_index);
    let moved = app.tab_manager.remove_tabs(sources);
    let loaded = moved.into_iter().map(|(tab, _)| tab).collect();
    let refused = place_in_tab(app, combined_index, loaded);
    // Nothing is refused after the check above; a tab that was would stay
    // open beside the others rather than be dropped with its text.
    let refused = refused.into_iter().map(|tab| (tab, None)).collect();
    app.tab_manager.insert_tabs(combined_index + 1, refused);

    crate::app::app_state::frame::begin_layout_transition(app);
    rebalance_combined_workspace_layout(app, combined_index);
    show_transferred_tab(app, combined_index);
    true
}

/// Whether each tab's active view is in its layout, which is where the next
/// tab combined with it goes.
fn all_can_be_combined(app: &ScratchpadApp, indices: &[usize]) -> bool {
    indices
        .iter()
        .all(|&index| app.tab_manager.tabs[index].has_place_beside_active_view())
}

/// Combines `tabs` into the tab at `index` in order and returns those that
/// found no place in its layout.
fn place_in_tab(
    app: &mut ScratchpadApp,
    index: usize,
    tabs: Vec<WorkspaceTab>,
) -> Vec<WorkspaceTab> {
    let mut refused = Vec::new();
    for tab in tabs {
        let target = &mut app.tab_manager.tabs[index];
        if let Err(tab) = target.combine_with_tab(tab, SplitAxis::Vertical, false, 0.5) {
            refused.push(*tab);
        }
    }
    app.tab_manager.reindex_tab(index);
    refused
}

pub(super) fn promote_view_to_tab_command(app: &mut ScratchpadApp, view_id: ViewId) {
    app.reload_settings_before_workspace_change();

    let source_index = app.tab_manager.active_tab_index;
    if !app.load_tabs(&[source_index]) {
        return;
    }
    let promoted_tab = app
        .tab_manager
        .tabs
        .as_mut_slice()
        .get_mut(source_index)
        .and_then(|tab| tab.promote_view_to_new_tab(view_id));
    let Some(promoted_tab) = promoted_tab else {
        return;
    };

    crate::app::app_state::frame::begin_layout_transition(app);
    workspace::lifecycle::append_transferred_tab(app, promoted_tab);
    workspace::request_session_persist(app);
}

pub(super) fn promote_tab_files_to_tabs_command(app: &mut ScratchpadApp, index: usize) {
    if index >= app.tab_manager.tabs.len() {
        return;
    }
    if index == app.tab_manager.active_tab_index {
        app.reload_settings_before_workspace_change();
    }
    if !summary::can_promote_all_files(&app.tab_manager.tabs[index]) || !app.load_tabs(&[index]) {
        return;
    }

    let Some((tab, _)) = app.tab_manager.remove_tabs(&[index]).pop() else {
        return;
    };
    let active_buffer_id = tab.active_buffer().id;
    let mut promoted_tabs = tab.into_tabs_per_file();
    if promoted_tabs.is_empty() {
        promoted_tabs.push(WorkspaceTab::untitled());
    }
    let active_tab_offset = promoted_tabs
        .iter()
        .position(|tab| tab.active_buffer().id == active_buffer_id)
        .unwrap_or(0);
    let promoted = promoted_tabs.into_iter().map(|tab| (tab, None)).collect();
    app.tab_manager.insert_tabs(index, promoted);

    crate::app::app_state::frame::begin_layout_transition(app);
    show_transferred_tab(app, index + active_tab_offset);
    workspace::request_session_persist(app);
}

fn rebalance_combined_workspace_layout(app: &mut ScratchpadApp, index: usize) {
    let reflow_axis = app.state.workspace_reflow_axis;
    if let Some(tab) = app.tab_manager.tabs.get_mut(index) {
        let _ = tab.rebalance_views_equally_for_axis(reflow_axis);
    }
}

/// Makes the tab at `index` the active one after tabs moved into or out of it.
fn show_transferred_tab(app: &mut ScratchpadApp, index: usize) {
    app.tab_manager.set_active_tab_index_clamped(index);
    workspace::ensure_active_tab_slot_selected(app);
    app.tab_manager.pending_scroll_to_active = true;
    workspace::request_focus_for_active_view(app);
    app.tab_manager.mark_session_dirty();
}

#[cfg(test)]
mod tests;
