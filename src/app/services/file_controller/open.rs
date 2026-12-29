use super::FileController;
use super::support::LoadedFile;
use crate::app::app_state::{
    PendingBackgroundAction, PendingOpenTabsAction, ScratchpadApp, StatusDomain, StatusSeverity,
    workspace,
};
use crate::app::commands::{AppCommand, WorkspaceCommand};
use crate::app::diagnostics;
use crate::app::domain::{
    BufferId, BufferState, OpenFileAliases, PathOwner, TabManager, WorkspaceTab,
};
use crate::app::path_identity::alias_index::{AliasIndex, ObservedPath};
use crate::app::services::background_io::{ColdFileShellResult, LoadedPathResult};
use crate::app::services::file_service::FileService;
use crate::app::services::session_store::activity::{self, ActivityKind};
use crate::app::services::session_store::{ColdSessionTab, RetainedTarget};
use crate::app::utils::summarize_open_results;
use std::path::{Path, PathBuf};

#[cfg(not(test))]
const LAZY_OPEN_BATCH_THRESHOLD: usize = 2_048;
#[cfg(test)]
const LAZY_OPEN_BATCH_THRESHOLD: usize = 4;
#[cfg(not(test))]
const LARGE_FILE_STAGED_OPEN_BYTES: u64 = 128 * 1024 * 1024;
#[cfg(test)]
const LARGE_FILE_STAGED_OPEN_BYTES: u64 = 16;
#[cfg(not(test))]
const LARGE_FILE_FIRST_VISIBLE_BYTES: usize = 192 * 1024;
#[cfg(test)]
const LARGE_FILE_FIRST_VISIBLE_BYTES: usize = 8;

pub(crate) enum OpenPathOutcome {
    Opened { artifact_warning: Option<String> },
    AlreadyOpen,
    Failed,
}

#[derive(Default)]
pub(crate) struct OpenBatchSummary {
    pub(crate) opened_count: usize,
    pub(crate) duplicate_count: usize,
    pub(crate) failure_count: usize,
    pub(crate) artifact_count: usize,
    pub(crate) last_artifact_warning: Option<String>,
}

/// Cold tabs accepted from one shell batch, and the identities they claim.
struct ColdShellBatch {
    tabs: Vec<(WorkspaceTab, ColdSessionTab)>,
    known_documents: std::collections::HashSet<String>,
    open_files: OpenFileAliases,
    /// The files of `tabs`, which are not in the strip yet.
    queued_files: AliasIndex<()>,
}

impl ColdShellBatch {
    fn new(open: &TabManager, shells: usize) -> Self {
        let open_buffers = open.tabs.iter().flat_map(WorkspaceTab::buffers);
        Self {
            tabs: Vec::with_capacity(shells),
            known_documents: open_buffers.map(|buffer| buffer.temp_id.clone()).collect(),
            open_files: OpenFileAliases::default(),
            queued_files: AliasIndex::default(),
        }
    }

    /// Whether a tab that is open, or waiting in this batch, has the file.
    fn has_file(&mut self, open: &TabManager, path: &ObservedPath) -> bool {
        self.queued_files.find(path).is_some()
            || open.path_owner_among(&mut self.open_files, path).is_some()
    }
}

impl OpenBatchSummary {
    pub(crate) fn record_outcome(&mut self, outcome: OpenPathOutcome) {
        match outcome {
            OpenPathOutcome::Opened { artifact_warning } => {
                self.opened_count += 1;
                if let Some(warning) = artifact_warning {
                    self.artifact_count += 1;
                    self.last_artifact_warning = Some(warning);
                }
            }
            OpenPathOutcome::AlreadyOpen => {
                self.duplicate_count += 1;
            }
            OpenPathOutcome::Failed => {
                self.failure_count += 1;
            }
        }
    }

    fn log_message(&self) -> String {
        format!(
            "Open file batch completed: opened={}, duplicates={}, failed={}, artifacts={}",
            self.opened_count, self.duplicate_count, self.failure_count, self.artifact_count
        )
    }
}

impl FileController {
    pub(crate) fn open_file(app: &mut ScratchpadApp) {
        Self::handle_open_dialog(app, crate::app::platform_file::OpenFileDialogKind::OpenFile);
    }

    pub(crate) fn open_file_here(app: &mut ScratchpadApp) {
        Self::handle_open_dialog(
            app,
            crate::app::platform_file::OpenFileDialogKind::OpenFileHere,
        );
    }

    pub(crate) fn open_paths_async(app: &mut ScratchpadApp, paths: Vec<PathBuf>) {
        Self::handle_external_paths(app, paths, Self::open_selected_paths_async);
    }

    pub(crate) fn open_paths_here_async(app: &mut ScratchpadApp, paths: Vec<PathBuf>) {
        Self::handle_external_paths(app, paths, Self::open_selected_paths_here_async);
    }

    /// Opens the files of a command line, where a name without a file stands
    /// for a new one, as in all `open_external` functions.
    pub(crate) fn open_external_paths(app: &mut ScratchpadApp, paths: Vec<PathBuf>) {
        Self::open_external_paths_async(app, paths);
        app.wait_for_background_io_idle();
    }

    pub(crate) fn open_external_paths_async(app: &mut ScratchpadApp, paths: Vec<PathBuf>) {
        Self::handle_external_paths(app, paths, |app, paths| {
            Self::open_selected_paths_impl(app, paths, true);
        });
    }

    pub(crate) fn open_external_paths_here(app: &mut ScratchpadApp, paths: Vec<PathBuf>) {
        Self::open_external_paths_here_async(app, paths);
        app.wait_for_background_io_idle();
    }

    pub(crate) fn open_external_paths_here_async(app: &mut ScratchpadApp, paths: Vec<PathBuf>) {
        Self::handle_external_paths(app, paths, |app, paths| {
            Self::open_selected_paths_here_impl(app, paths, true);
        });
    }

    /// Blocking open used by tests that need the files installed on return.
    #[cfg(test)]
    pub(crate) fn open_paths(app: &mut ScratchpadApp, paths: Vec<PathBuf>) {
        Self::open_paths_async(app, paths);
        app.wait_for_background_io_idle();
    }

    pub(crate) fn open_external_paths_into_tab(
        app: &mut ScratchpadApp,
        target_index: usize,
        paths: Vec<PathBuf>,
    ) {
        Self::open_external_paths_into_tab_with(
            app,
            target_index,
            paths,
            Self::open_external_paths_here,
        );
    }

    pub(crate) fn open_external_paths_into_tab_async(
        app: &mut ScratchpadApp,
        target_index: usize,
        paths: Vec<PathBuf>,
    ) {
        Self::open_external_paths_into_tab_with(
            app,
            target_index,
            paths,
            Self::open_external_paths_here_async,
        );
    }

    fn open_external_paths_into_tab_with(
        app: &mut ScratchpadApp,
        target_index: usize,
        paths: Vec<PathBuf>,
        open_paths: fn(&mut ScratchpadApp, Vec<PathBuf>),
    ) {
        if paths.is_empty() {
            return;
        }

        if target_index >= app.tab_manager.tabs.as_slice().len() {
            app.state.status.set_status_with_detail(
                StatusSeverity::Error,
                StatusDomain::File,
                "Could not add startup files to that tab.",
                format!("Startup /addto:index:{}: no such tab.", target_index + 1),
            );
            return;
        }

        crate::app::commands::handle_command(
            app,
            AppCommand::Workspace(WorkspaceCommand::ActivateTab {
                index: target_index,
            }),
        );
        open_paths(app, paths);
    }

    pub(super) fn open_selected_paths_async(app: &mut ScratchpadApp, paths: Vec<PathBuf>) {
        Self::open_selected_paths_impl(app, paths, false);
    }

    /// `or_new`: a name without a file opens as an empty document.
    fn open_selected_paths_impl(app: &mut ScratchpadApp, paths: Vec<PathBuf>, or_new: bool) {
        Self::prepare_to_open_paths(app);
        let batch = Self::prepare_open_batch(
            app,
            paths,
            |app, path, owner| {
                Self::activate_open_path(app, path, owner);
                OpenPathOutcome::AlreadyOpen
            },
            || OpenPathOutcome::AlreadyOpen,
        );
        let duplicate_count = batch.resolved.len();
        let pending_paths = batch.pending_paths;

        if pending_paths.is_empty() {
            Self::apply_open_summary(
                app,
                OpenBatchSummary {
                    duplicate_count,
                    ..OpenBatchSummary::default()
                },
            );
            return;
        }

        if pending_paths.len() >= LAZY_OPEN_BATCH_THRESHOLD
            && !app.state.persistence.session_restore_failed
            && !app.state.persistence.session_store.writes_blocked()
        {
            Self::open_selected_paths_as_cold_tabs(app, pending_paths, duplicate_count, or_new);
            return;
        }

        Self::stage_large_file_previews(app, &pending_paths);
        app.queue_background_path_loads_streaming(
            pending_paths,
            PendingBackgroundAction::OpenTabs(PendingOpenTabsAction {
                accumulator: OpenBatchSummary {
                    duplicate_count,
                    ..OpenBatchSummary::default()
                },
                or_new,
            }),
        );
    }

    fn stage_large_file_previews(app: &mut ScratchpadApp, paths: &[PathBuf]) {
        let mut staged = false;
        for path in paths {
            let Ok(disk_state) = FileService::read_disk_state(path) else {
                continue;
            };
            if disk_state.len < LARGE_FILE_STAGED_OPEN_BYTES {
                continue;
            }
            let Ok(window) =
                FileService::read_first_visible_window(path, LARGE_FILE_FIRST_VISIBLE_BYTES)
            else {
                continue;
            };
            let mut buffer = BufferState::with_encoding(
                path.file_name().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                ),
                window.text,
                Some(path.clone()),
                window.encoding_name,
                window.has_bom,
            );
            buffer.sync_to_disk_state(Some(disk_state));
            buffer.mark_as_loading_preview();
            Self::mark_settings_buffer(app, &mut buffer);
            crate::app::app_state::workspace_controller::append_tab(app, WorkspaceTab::new(buffer));
            staged = true;
        }
        if staged {
            Self::activate_workspace_after_staged_open(app);
            app.state.status.set_info_status_in_domain(
                StatusDomain::File,
                "Showing the first window while the large file finishes loading.",
            );
        }
    }

    fn open_selected_paths_as_cold_tabs(
        app: &mut ScratchpadApp,
        paths: Vec<PathBuf>,
        duplicate_count: usize,
        or_new: bool,
    ) {
        app.queue_background_cold_file_shells(
            paths,
            PendingOpenTabsAction {
                accumulator: OpenBatchSummary {
                    duplicate_count,
                    ..OpenBatchSummary::default()
                },
                or_new,
            },
        );
    }

    pub(crate) fn apply_async_cold_file_shells_result(
        app: &mut ScratchpadApp,
        action: PendingOpenTabsAction,
        shells: Vec<ColdFileShellResult>,
        selected_path: Option<&Path>,
    ) {
        let mut summary = action.accumulator;
        let mut batch = ColdShellBatch::new(&app.tab_manager, shells.len());
        for shell in shells {
            let path = Self::release_pending_open_path(app, &shell.path);
            Self::accept_cold_file_shell(app, &mut batch, &mut summary, (path, shell));
        }
        Self::install_cold_file_tabs(app, batch.tabs, selected_path);
        app.apply_current_tab_ordering();
        Self::finalize_cold_file_shell_open(app, summary);
    }

    fn accept_cold_file_shell(
        app: &mut ScratchpadApp,
        batch: &mut ColdShellBatch,
        summary: &mut OpenBatchSummary,
        (path, shell): (ObservedPath, ColdFileShellResult),
    ) {
        if batch.has_file(&app.tab_manager, &path) {
            summary.record_outcome(OpenPathOutcome::AlreadyOpen);
            return;
        }
        let (mut tab, mut cold_tab) = match shell.result {
            Ok(shell_tab) => shell_tab,
            Err(error) => {
                Self::record_open_failure(app, summary, "open_file_shell", &shell.path, &error);
                return;
            }
        };
        if tab
            .buffers()
            .any(|buffer| batch.known_documents.contains(&buffer.temp_id))
        {
            // The retained document is already open; reopen it through history.
            if let Some(buffer) = tab.buffers().find(|buffer| {
                buffer
                    .path
                    .as_ref()
                    .is_some_and(|path| crate::app::paths_match(path, &shell.path))
            }) {
                let document = buffer.temp_id.clone();
                app.queue_retained_open(
                    RetainedTarget::Document(document.clone()),
                    Some(document),
                    None,
                );
            }
            return;
        }
        Self::claim_cold_files(app, batch, &path, (&mut tab, &mut cold_tab));
        batch
            .known_documents
            .extend(tab.buffers().map(|buffer| buffer.temp_id.clone()));
        batch.tabs.push((tab, cold_tab));
        summary.record_outcome(OpenPathOutcome::Opened {
            artifact_warning: None,
        });
    }

    fn install_cold_file_tabs(
        app: &mut ScratchpadApp,
        tabs: Vec<(WorkspaceTab, ColdSessionTab)>,
        selected_path: Option<&Path>,
    ) {
        let documents: Vec<_> = tabs
            .iter()
            .flat_map(|(tab, _)| tab.buffers())
            .map(|b| b.temp_id.clone())
            .collect();
        let installed = !tabs.is_empty();
        app.tab_manager.append_cold_file_tabs(tabs);
        activity::record_installed(app, &documents, ActivityKind::Opened);
        if !installed {
            return;
        }
        let index = app.tab_manager.tabs.len() - 1;
        if let Some((selected, _)) =
            selected_path.and_then(|path| app.tab_manager.find_tab_by_path(path))
        {
            // The selected file arrived first. Restore requested order after
            // installing the inactive batch without loading it a second time.
            app.tab_manager.reorder_tab(selected, index);
        }
        app.tab_manager.set_active_tab_index_clamped(index);
        if let Some(cold) = app.tab_manager.cold_session_tabs().get(&index).cloned() {
            app.queue_session_tab_hydration(index, cold, false);
        }
        Self::activate_workspace_after_staged_open(app);
    }

    fn record_open_failure(
        app: &mut ScratchpadApp,
        summary: &mut OpenBatchSummary,
        operation: &'static str,
        path: &Path,
        error: &str,
    ) {
        crate::app::services::session_manager::note_file_refusal(app, path, error);
        diagnostics::record_io_error(operation, Some(path), "file_controller::open", &error);
        summary.record_outcome(OpenPathOutcome::Failed);
    }

    /// Claims the files of a shell for its tab. One that a tab has already is
    /// left to that tab, and its document here kept as a recovered copy.
    fn claim_cold_files(
        app: &ScratchpadApp,
        batch: &mut ColdShellBatch,
        opened: &ObservedPath,
        (tab, cold): (&mut WorkspaceTab, &mut ColdSessionTab),
    ) {
        for buffer in tab.buffers_mut() {
            let Some(path) = buffer.path_key.as_ref().map(|key| opened.or_again(key)) else {
                continue;
            };
            if batch.has_file(&app.tab_manager, &path) {
                buffer.recover_as_untitled("recovered");
                cold.detach_file(buffer);
            } else {
                batch.queued_files.insert(path, ());
            }
        }
    }

    fn activate_workspace_after_staged_open(app: &mut ScratchpadApp) {
        crate::app::app_state::settings_controller::activate_workspace_surface(app);
        crate::app::app_state::workspace::select_only_tab_slot(
            app,
            crate::app::app_state::workspace::active_tab_slot_index(app),
        );
        crate::app::app_state::workspace::request_focus_for_active_view(app);
        crate::app::app_state::workspace::ensure_active_tab_slot_selected(app);
        crate::app::app_state::search_runtime::mark_search_dirty(app);
    }

    fn finalize_cold_file_shell_open(app: &mut ScratchpadApp, summary: OpenBatchSummary) {
        if summary.opened_count > 0 {
            // Keep the first-visible path non-blocking. The normal session manager
            // captures and persists the completed cold-shell batch on its background
            // lane instead of serializing 10,000 tabs on this UI callback.
            app.tab_manager.mark_session_dirty();
        }
        Self::apply_open_summary(app, summary);
    }

    /// Shows the tab that has `path` open; false when none has.
    pub(super) fn activate_existing_path(app: &mut ScratchpadApp, path: &Path) -> bool {
        let key = crate::app::CanonicalPathKey::from_path(path);
        let Some(owner) = app.tab_manager.path_owner(&key) else {
            return false;
        };
        Self::activate_open_path(app, path, owner);
        true
    }

    /// Shows the tab and view of `path`'s owner.
    pub(super) fn activate_open_path(
        app: &mut ScratchpadApp,
        path: &Path,
        (_, index, view_id): PathOwner,
    ) {
        crate::app::commands::handle_command(
            app,
            AppCommand::Workspace(WorkspaceCommand::ActivateTab { index }),
        );
        crate::app::commands::handle_command(
            app,
            AppCommand::Workspace(WorkspaceCommand::ActivateView { view_id }),
        );
        if crate::app::app_state::settings_state::is_settings_file_path(app, path) {
            crate::app::app_state::settings_state::mark_active_buffer_as_settings_file(app);
        }
    }

    /// Says that the document just opened has no file yet: a name that was
    /// mistyped opens like one that is meant to be new.
    pub(super) fn new_file_message(app: &ScratchpadApp) -> Option<String> {
        let buffer = app.tab_manager.active_tab()?.active_buffer();
        buffer
            .awaits_first_save()
            .then(|| format!("{} is a new file. Saving creates it.", buffer.name))
    }

    fn apply_open_summary(app: &mut ScratchpadApp, summary: OpenBatchSummary) {
        Self::apply_open_status(
            app,
            summarize_open_results(
                summary.opened_count,
                summary.duplicate_count,
                summary.failure_count,
                summary.artifact_count,
                summary.last_artifact_warning.clone(),
            )
            .or_else(|| Self::new_file_message(app)),
            summary.failure_count > 0 || summary.artifact_count > 0,
            summary.log_message(),
        );
    }

    pub(crate) fn apply_async_open_tabs_result(
        app: &mut ScratchpadApp,
        open_files: &mut OpenFileAliases,
        action: PendingOpenTabsAction,
        results: Vec<LoadedPathResult>,
    ) {
        let mut action = action;
        for loaded in results {
            Self::process_open_tab_result(app, open_files, &mut action.accumulator, loaded);
        }

        Self::finalize_open_tabs(app, action);
    }

    /// Streaming entry point: consume one `LoadedPathResult` from a partial
    /// `PathsLoaded` message. Borrows the accumulator on the action so the
    /// caller can keep the action in `pending_background_actions` for further
    /// partials. `open_files` serves all results applied in one turn.
    pub(crate) fn process_open_tab_result(
        app: &mut ScratchpadApp,
        open_files: &mut OpenFileAliases,
        summary: &mut OpenBatchSummary,
        loaded: LoadedPathResult,
    ) {
        if app.state.cancelled_loading_previews.remove(&loaded.path) {
            return;
        }
        let path = Self::release_pending_open_path(app, &loaded.path);
        let owner = app.tab_manager.path_owner_among(open_files, &path);
        let preview = owner.filter(|&(buffer, index, _)| {
            let tab = &app.tab_manager.tabs[index];
            tab.buffer_by_id(buffer)
                .is_some_and(|buffer| buffer.is_loading_preview)
        });
        if let Some(tab) = loaded.retained_tab {
            if let Some((buffer_id, index, _)) = preview {
                Self::remove_preview(app, index, buffer_id);
            }
            let opened = workspace::lifecycle::install_archive_among(app, open_files, tab);
            summary.record_outcome(if opened {
                OpenPathOutcome::Opened {
                    artifact_warning: None,
                }
            } else {
                OpenPathOutcome::AlreadyOpen
            });
            return;
        }
        if let Some((buffer_id, index, _)) = preview {
            Self::replace_staged_large_file_preview(app, summary, index, buffer_id, loaded);
            return;
        }
        if let Some(owner) = owner {
            Self::activate_open_path(app, &loaded.path, owner);
            summary.record_outcome(OpenPathOutcome::AlreadyOpen);
            return;
        }
        match loaded.result {
            Ok(buffer) => Self::install_loaded_file(app, open_files, summary, (&path, buffer)),
            Err(error) => {
                Self::record_open_failure(app, summary, "open_file", &loaded.path, &error);
            }
        }
    }

    /// Opens a loaded file that no tab has open in a new tab.
    fn install_loaded_file(
        app: &mut ScratchpadApp,
        open_files: &mut OpenFileAliases,
        summary: &mut OpenBatchSummary,
        (path, buffer): (&ObservedPath, BufferState),
    ) {
        let deferred_refresh = Self::deferred_buffer_refresh(&buffer);
        let LoadedFile {
            artifact_warning,
            mut buffer,
            ..
        } = LoadedFile::from_buffer(buffer);
        Self::mark_settings_buffer(app, &mut buffer);
        let tab = WorkspaceTab::new(buffer);
        let files = open_files.arriving(&app.tab_manager, &tab, std::slice::from_ref(path));
        crate::app::app_state::workspace_controller::append_tab(app, tab);
        open_files.installed(&app.tab_manager, files);
        crate::app::app_state::workspace::ensure_active_tab_slot_selected(app);
        Self::queue_deferred_buffer_refreshes(app, deferred_refresh);
        crate::app::app_state::search_runtime::mark_search_dirty(app);
        workspace::request_focus_for_active_view(app);
        summary.record_outcome(OpenPathOutcome::Opened { artifact_warning });
    }

    /// Takes the preview `buffer_id` out of tab `index`. Other documents that
    /// were put beside it stay open.
    fn remove_preview(app: &mut ScratchpadApp, index: usize, buffer_id: BufferId) {
        let tab = &mut app.tab_manager.tabs.as_mut_slice()[index];
        if tab.buffers().all(|buffer| buffer.id == buffer_id) {
            app.tab_manager.close_tab_internal(index);
            return;
        }
        let views: Vec<_> = tab
            .layout
            .views()
            .iter()
            .filter(|view| view.buffer_id == buffer_id)
            .map(|view| view.id)
            .collect();
        for view in views {
            tab.close_view(view);
        }
        app.tab_manager.rebuild_buffer_tab_index();
        app.tab_manager.mark_session_dirty();
        crate::app::app_state::frame::begin_layout_transition(app);
        crate::app::app_state::search_runtime::mark_search_dirty(app);
        workspace::request_focus_for_active_view(app);
    }

    fn replace_staged_large_file_preview(
        app: &mut ScratchpadApp,
        summary: &mut OpenBatchSummary,
        tab_index: usize,
        buffer_id: BufferId,
        loaded: LoadedPathResult,
    ) {
        match loaded.result {
            Ok(loaded) => {
                let LoadedFile {
                    artifact_warning,
                    mut buffer,
                    ..
                } = LoadedFile::from_buffer(loaded);
                Self::mark_settings_buffer(app, &mut buffer);
                let tab = &mut app.tab_manager.tabs.as_mut_slice()[tab_index];
                let Some(buffer) = tab.replace_buffer_from_loaded(buffer_id, buffer) else {
                    return;
                };
                let deferred_refresh = Self::deferred_buffer_refresh(buffer);
                let document = buffer.temp_id.clone();
                activity::record_installed(app, &[document], ActivityKind::Opened);
                app.tab_manager.set_active_tab_index_clamped(tab_index);
                Self::queue_deferred_buffer_refreshes(app, deferred_refresh);
                crate::app::app_state::search_runtime::mark_search_dirty(app);
                summary.record_outcome(OpenPathOutcome::Opened { artifact_warning });
            }
            Err(error) => {
                Self::remove_preview(app, tab_index, buffer_id);
                Self::record_open_failure(app, summary, "open_large_file", &loaded.path, &error);
            }
        }
    }

    /// Finalize a streaming open, persist session,
    /// emit summary status. Called after the last `PathsLoaded` partial
    /// (`is_partial: false`) is processed.
    pub(crate) fn finalize_open_tabs(app: &mut ScratchpadApp, action: PendingOpenTabsAction) {
        let summary = action.accumulator;
        if summary.opened_count > 0 {
            app.tab_manager.mark_session_dirty();
        }

        Self::apply_open_summary(app, summary);
    }
}

#[cfg(test)]
mod path_work_tests;
#[cfg(test)]
mod tests;
