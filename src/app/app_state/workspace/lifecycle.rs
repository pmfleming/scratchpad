use super::super::{ScratchpadApp, StatusDomain, StatusSeverity};
use crate::app::app_state::RECENTLY_CLOSED_FILE_LIMIT;
use crate::app::app_state::settings_controller;
use crate::app::app_state::workspace;
use crate::app::diagnostics;
use crate::app::domain::{BufferId, OpenFileAliases, ViewId, WorkspaceTab};
use crate::app::path_identity::alias_index::ObservedPath;
use crate::app::services::file_controller::FileController;
use crate::app::services::session_store::activity::ActivityKind;
use crate::app::services::settings_store::{FileOpenDisposition, NewTabPlacement};
use crate::app::utils::pluralize;
use std::collections::HashSet;
use std::path::PathBuf;

pub(crate) fn new_tab(app: &mut ScratchpadApp) {
    append_created_tab(app, WorkspaceTab::untitled());
}

pub(crate) fn append_created_tab(app: &mut ScratchpadApp, tab: WorkspaceTab) {
    create_workspace_tab(app, tab, Some(ActivityKind::Created));
}

pub(crate) fn open_file(app: &mut ScratchpadApp) {
    if matches!(
        app.state.app_settings.file_open_disposition(),
        FileOpenDisposition::CurrentTab
    ) {
        FileController::open_file_here(app);
    } else {
        FileController::open_file(app);
    }
}

pub(crate) fn open_file_here(app: &mut ScratchpadApp) {
    FileController::open_file_here(app);
}

pub(crate) fn open_user_manual(app: &mut ScratchpadApp) {
    let path = workspace::user_manual_path(app).to_path_buf();
    if !path.is_file() {
        diagnostics::record_io_error(
            "open_user_manual",
            Some(&path),
            "workspace::lifecycle",
            &"User manual not found",
        );
        app.state.status.set_status_with_detail(
            StatusSeverity::Error,
            StatusDomain::File,
            "Could not open the user manual.",
            path.display().to_string(),
        );
        return;
    }

    settings_controller::activate_workspace_surface(app);
    FileController::open_paths_async(app, vec![path]);
}

pub(crate) fn save_file(app: &mut ScratchpadApp) {
    FileController::save_file(app);
}

pub(crate) fn save_all_files(app: &mut ScratchpadApp) {
    let targets = save_all_targets(app);
    save_targets(app, targets);
}

/// Continues Save All after a save dialog with the `views` it had not reached.
/// Views closed or saved meanwhile drop out.
pub(crate) fn save_views(app: &mut ScratchpadApp, views: Vec<ViewId>) {
    let targets = views
        .into_iter()
        .filter_map(|view_id| {
            let tabs = app.tab_manager.tabs.as_slice();
            let tab_index = tabs
                .iter()
                .position(|tab| tab.layout.contains_view(view_id))?;
            tabs[tab_index]
                .buffer_for_view(view_id)
                .is_some_and(|buffer| buffer.is_dirty)
                .then_some((tab_index, view_id))
        })
        .collect();
    save_targets(app, targets);
}

fn save_targets(app: &mut ScratchpadApp, targets: Vec<(usize, ViewId)>) {
    let active_tab_index = app.tab_manager.active_tab_index;
    let active_view_ids = app
        .tab_manager
        .tabs
        .as_slice()
        .iter()
        .map(|tab| tab.layout.active_view_id)
        .collect::<Vec<_>>();
    let had_targets = !targets.is_empty();
    let queued_count = save_targets_until_prompt(app, targets);

    app.tab_manager
        .set_active_tab_index_clamped(active_tab_index);
    for (tab, view_id) in app
        .tab_manager
        .tabs
        .as_mut_slice()
        .iter_mut()
        .zip(active_view_ids)
    {
        tab.activate_view(view_id);
    }
    workspace::request_focus_for_active_view(app);
    if !had_targets {
        return;
    }
    if queued_count > 0 && workspace::pending_action(app).is_none() {
        app.state.status.set_info_status_in_domain(
            StatusDomain::File,
            format!("Saving {}.", pluralize(queued_count, "file")),
        );
    }
    app.tab_manager.mark_session_dirty();
    workspace::request_session_persist(app);
}

/// Saves each target view in turn, stopping when a save needs a prompt or a
/// save dialog; the dialog resumes the rest when it closes.
/// Returns how many saves were queued.
fn save_targets_until_prompt(app: &mut ScratchpadApp, targets: Vec<(usize, ViewId)>) -> usize {
    let mut queued_count = 0;
    let mut targets = targets.into_iter();
    while let Some((tab_index, view_id)) = targets.next() {
        let Some(tab_index) = app.tab_manager.tab_index_of_view(view_id, tab_index) else {
            continue;
        };
        app.tab_manager.set_active_tab_index_clamped(tab_index);
        if let Some(tab) = app.tab_manager.tabs.as_mut_slice().get_mut(tab_index) {
            tab.activate_view(view_id);
        }
        if FileController::save_file_at(app, tab_index) {
            queued_count += 1;
        }
        if workspace::pending_action(app).is_some() {
            break;
        }
        let waits_for_dialog = app
            .tab_manager
            .tabs
            .as_slice()
            .get(tab_index)
            .is_some_and(|tab| {
                FileController::is_choosing_save_path_for(app, tab.active_buffer().id)
            });
        if waits_for_dialog {
            app.state
                .save_all_remaining
                .extend(targets.map(|(_, view_id)| view_id));
            break;
        }
    }
    queued_count
}

pub(crate) fn save_file_at(app: &mut ScratchpadApp, index: usize) -> bool {
    FileController::save_file_at(app, index)
}

pub(crate) fn save_file_as(app: &mut ScratchpadApp) {
    FileController::save_file_as(app);
}

pub(crate) fn perform_close_tab(app: &mut ScratchpadApp, index: usize) {
    perform_close_tab_no_persist(app, index);
}

pub(crate) fn perform_close_tab_no_persist(app: &mut ScratchpadApp, index: usize) {
    perform_close_tabs(app, vec![index]);
}

/// Closes the tabs at `indices`, each once, in this order. Those with
/// something to keep leave together, once one commit has stored them all.
pub(crate) fn perform_close_tabs(app: &mut ScratchpadApp, mut indices: Vec<usize>) {
    use crate::app::services::session_manager::{commit_closes, plan_tab_closes};
    indices.retain(|&index| index < app.tab_manager.tabs.len());
    let closes = plan_tab_closes(app, &indices);
    for reason in closes.refused {
        app.state.status.report_session_save_failed(reason);
    }
    close_tabs_internal(app, &closes.now);
    commit_closes(app, closes.after_commit);
}

pub(crate) fn reopen_archived_tab(app: &mut ScratchpadApp, token: &str) {
    if app.startup_restore_pending() || app.state.persistence.session_restore_failed {
        return;
    }
    app.queue_retained_open(
        crate::app::services::session_store::RetainedTarget::Archive(token.to_owned()),
        None,
        None,
    );
}

pub(crate) fn install_archive(app: &mut ScratchpadApp, tab: WorkspaceTab) -> bool {
    install_archive_among(app, &mut OpenFileAliases::default(), tab)
}

/// Opens a tab restored from the store, for a sweep that opens many. False
/// when all its documents are open already.
pub(crate) fn install_archive_among(
    app: &mut ScratchpadApp,
    open_files: &mut OpenFileAliases,
    mut tab: WorkspaceTab,
) -> bool {
    let arriving: HashSet<_> = tab
        .buffers()
        .map(|buffer| buffer.temp_id.as_str())
        .collect();
    let live_documents: HashSet<_> = app
        .tab_manager
        .tabs
        .as_slice()
        .iter()
        .flat_map(WorkspaceTab::buffers)
        .filter(|live| arriving.contains(live.temp_id.as_str()))
        .map(|live| live.temp_id.clone())
        .collect();
    if tab
        .buffers()
        .all(|buffer| live_documents.contains(&buffer.temp_id))
    {
        return false;
    }
    let shared_views: Vec<_> = tab
        .layout
        .views()
        .iter()
        .filter(|view| {
            tab.buffer_by_id(view.buffer_id)
                .is_some_and(|buffer| live_documents.contains(&buffer.temp_id))
        })
        .map(|view| view.id)
        .collect();
    for view in shared_views {
        tab.close_view(view);
    }
    let mut files = Vec::new();
    for buffer in tab.buffers_mut() {
        let Some(path) = buffer.path_key.as_ref().map(ObservedPath::again) else {
            continue;
        };
        // A restored split must not steal a path from an already-open tab, nor
        // have one file in two of its documents.
        let open = app.tab_manager.path_owner_among(open_files, &path);
        if open.is_some()
            || files
                .iter()
                .any(|file: &ObservedPath| file.key().matches(path.key()))
        {
            if let Some(document) = buffer.pending_reopen_original.take() {
                *buffer.document_mut() = *document;
                buffer.pending_reopen_external = None;
                buffer.refresh_text_metadata();
            }
            buffer.recover_as_untitled("recovered");
        } else {
            files.push(path);
        }
    }
    let files = open_files.arriving(&app.tab_manager, &tab, &files);
    create_workspace_tab(app, tab, Some(ActivityKind::Opened));
    open_files.installed(&app.tab_manager, files);
    true
}

pub(crate) fn append_tab(app: &mut ScratchpadApp, tab: WorkspaceTab) {
    create_workspace_tab(app, tab, Some(ActivityKind::Opened));
}

pub(crate) fn append_transferred_tab(app: &mut ScratchpadApp, tab: WorkspaceTab) {
    create_workspace_tab(app, tab, None);
}

fn create_workspace_tab(app: &mut ScratchpadApp, tab: WorkspaceTab, kind: Option<ActivityKind>) {
    let documents: Vec<_> = tab
        .buffers()
        .filter(|b| !b.is_loading_preview)
        .map(|b| b.temp_id.clone())
        .collect();
    app.reload_settings_before_workspace_change();
    crate::app::app_state::frame::begin_layout_transition(app);
    let index = new_tab_insert_index(app);
    app.tab_manager.insert_tab(index, tab);
    if let Some(kind) = kind {
        crate::app::services::session_store::activity::record_installed(app, &documents, kind);
    }
    app.apply_history_budget_to_open_buffers();
    app.apply_current_tab_ordering();
    settings_controller::activate_workspace_surface(app);
    crate::app::app_state::workspace::select_only_tab_slot(
        app,
        crate::app::app_state::workspace::active_tab_slot_index(app),
    );
    crate::app::app_state::search_runtime::mark_search_dirty(app);
    workspace::request_focus_for_active_view(app);
}

/// Where a newly opened tab goes, by workspace index, per "Place new files".
pub(crate) fn new_tab_insert_index(app: &ScratchpadApp) -> usize {
    match app.state.app_settings.new_tab_placement() {
        NewTabPlacement::Start => 0,
        NewTabPlacement::End => app.tab_manager.tabs.as_slice().len(),
        NewTabPlacement::BeforeSelection => selected_workspace_tab_range(app).0,
        NewTabPlacement::AfterSelection => selected_workspace_tab_range(app).1 + 1,
    }
    .min(app.tab_manager.tabs.as_slice().len())
}

fn selected_workspace_tab_range(app: &ScratchpadApp) -> (usize, usize) {
    let mut first = None::<usize>;
    let mut last = None::<usize>;
    for workspace_index in app
        .state
        .workspace_selection
        .selected_slots()
        .filter_map(|slot_index| {
            crate::app::app_state::workspace::workspace_index_for_slot(app, slot_index)
        })
    {
        first = Some(first.map_or(workspace_index, |first| first.min(workspace_index)));
        last = Some(last.map_or(workspace_index, |last| last.max(workspace_index)));
    }

    if let (Some(first), Some(last)) = (first, last) {
        (first, last)
    } else {
        let active = app
            .tab_manager
            .active_tab_index
            .min(app.tab_manager.tabs.as_slice().len().saturating_sub(1));
        (active, active)
    }
}

/// Takes the tabs at `indices` out of the window, as if closed one after the
/// other in this order.
pub(crate) fn close_tabs_internal(app: &mut ScratchpadApp, indices: &[usize]) {
    if indices.is_empty() {
        return;
    }
    let closing = || {
        let tabs = app.tab_manager.tabs.as_slice();
        indices.iter().flat_map(|&index| tabs[index].buffers())
    };
    let buffers: Vec<_> = closing().map(|buffer| buffer.id).collect();
    let closed_file_paths = closing().filter_map(|buffer| buffer.path.clone()).collect();
    cancel_loading_previews(app, &buffers);
    let mut refreshes = indices.iter();
    let settings_refresh =
        refreshes.find_map(|&index| app.settings_toml_refresh_on_tab_close(index));
    crate::app::app_state::frame::begin_layout_transition(app);
    app.tab_manager.close_tabs(indices);
    app.hydrate_tab_if_needed(app.tab_manager.active_tab_index);
    record_recently_closed_file_paths(app, closed_file_paths);
    crate::app::app_state::workspace::ensure_active_tab_slot_selected(app);
    crate::app::app_state::search_runtime::mark_search_dirty(app);
    workspace::request_focus_for_active_view(app);
    app.apply_settings_toml_refresh(settings_refresh);
}

/// Lists `paths` as closed in this order. Only the last few of many are looked
/// at: each is compared with every listed file through the file system.
pub(crate) fn record_recently_closed_file_paths(app: &mut ScratchpadApp, paths: Vec<PathBuf>) {
    if !app.state.app_settings.recent_files_enabled() {
        return;
    }

    let closed_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .min(i64::MAX as u64) as i64;
    let mut seen = HashSet::new();
    let mut last: Vec<_> = paths
        .into_iter()
        .rev()
        .filter(|path| seen.insert(path.clone()))
        .take(RECENTLY_CLOSED_FILE_LIMIT)
        .collect();
    last.reverse();
    for path in last {
        app.state
            .recently_closed_files
            .retain(|existing| !crate::app::paths_match(&existing.path, &path));
        app.state.recently_closed_files.push_front(
            crate::app::services::settings_store::RecentlyClosedFile {
                path,
                closed_at_unix_seconds: Some(closed_at),
            },
        );
    }

    while app.state.recently_closed_files.len() > RECENTLY_CLOSED_FILE_LIMIT {
        app.state.recently_closed_files.pop_back();
    }

    app.state.app_settings.workspace.recently_closed_files =
        app.state.recently_closed_files.iter().cloned().collect();
    if let Err(error) = crate::app::app_state::settings_state::persist_settings_now(app) {
        app.state.status.report_settings_save_failed(error);
    }
}

pub(crate) fn cancel_loading_previews(app: &mut ScratchpadApp, buffers: &[BufferId]) {
    let cancelled: Vec<_> = app
        .tab_manager
        .tabs
        .as_slice()
        .iter()
        .flat_map(WorkspaceTab::buffers)
        .filter(|buffer| buffer.is_loading_preview && buffers.contains(&buffer.id))
        .filter_map(|buffer| {
            buffer
                .path
                .clone()
                .map(|path| (path, buffer.path_key.clone()))
        })
        .collect();
    for (path, key) in cancelled {
        app.state.background_io.cancel_path_imports(&path);
        app.state.cancelled_loading_previews.insert(path);
        if let Some(key) = key {
            app.state.pending_open_file_paths.remove(&key);
        }
    }
}

fn save_all_targets(app: &ScratchpadApp) -> Vec<(usize, ViewId)> {
    app.tab_manager
        .tabs
        .as_slice()
        .iter()
        .enumerate()
        .flat_map(|(tab_index, tab)| {
            let mut seen = HashSet::<BufferId>::new();
            tab.layout.views.iter().filter_map(move |view| {
                if !seen.insert(view.buffer_id) {
                    return None;
                }
                let buffer = tab.buffer_by_id(view.buffer_id)?;
                if !buffer.is_dirty {
                    return None;
                }
                Some((tab_index, view.id))
            })
        })
        .collect()
}
