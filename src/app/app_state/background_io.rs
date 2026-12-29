use super::{
    PendingActionKind, PendingBackgroundAction, PendingEncodingComplianceAction,
    PendingOpenTabsAction, PendingRetainedOpenAction, PendingSavePathAction,
    PendingSessionHydrationAction, PendingSessionPersistAction, PendingStartupRestoreAction,
    PendingTextMetadataAction, ScratchpadApp,
};
use crate::app::app_state::workspace::restore_conflict as workspace_restore_conflict;
use crate::app::diagnostics;
use crate::app::domain::{OpenFileAliases, StreamedTabs, WorkspaceTab};
use crate::app::services::background_io::{
    BackgroundIoRequest, BackgroundIoResult, BackgroundIoSendError, ColdFileShellResult,
    LoadedPathResult, OutstandingFenceBatch, PathLoadRequest, RestoredTabResult, SaveError,
};
use crate::app::services::file_controller::FileController;
use crate::app::services::session_manager;
use crate::app::services::session_store::{RestoreStatus, RestoredSession, SessionPersistRequest};
use crate::app::startup::StartupOptions;
use eframe::egui;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const BACKGROUND_IO_POLL_INTERVAL: Duration = Duration::from_millis(16);

mod fallback;
mod preparation;
mod queue;
mod shown_tab;

pub(super) use shown_tab::PATIENCE as SHOWN_TAB_PATIENCE;

impl ScratchpadApp {
    fn apply_retained_reopened_result(&mut self, request_id: u64, result: RestoredTabResult) {
        let Some(PendingBackgroundAction::ReopenRetained(mut action)) =
            self.take_pending_action(request_id, PendingActionKind::ReopenRetained)
        else {
            return;
        };
        if action.expected_epoch != self.state.persistence.session_store.history_epoch() {
            self.state.status.set_warning_status_in_domain(
                super::StatusDomain::History,
                "History changed while opening that document. Select the row again.",
            );
            return;
        }
        let Some((tab, restore_status)) = self.restored_tab_or_report(result) else {
            return;
        };
        let target = action
            .document
            .take()
            .unwrap_or_else(|| tab.active_buffer().temp_id.clone());
        let tabs = self.tab_manager.tabs.as_slice();
        let holds_target = |tab: &WorkspaceTab| tab.buffers().any(|b| b.temp_id == target);
        let cold_index = (0..tabs.len()).find(|index| {
            self.tab_manager.cold_session_tabs().contains_key(index) && holds_target(&tabs[*index])
        });
        if let Some(index) = cold_index {
            self.install_hydrated_tabs(vec![(index, *tab, restore_status)]);
        } else if !tabs.iter().any(holds_target) {
            crate::app::app_state::workspace::lifecycle::install_archive(self, *tab);
        }
        self.show_retained_document(&target, &action);
    }

    /// Activates the first view of the document `target`, at the edit and with
    /// the match the request was for.
    fn show_retained_document(&mut self, target: &str, action: &PendingRetainedOpenAction) {
        let mut tabs = self.tab_manager.tabs.as_slice().iter().enumerate();
        let location = tabs.find_map(|(index, tab)| {
            let buffer = tab.buffers().find(|b| b.temp_id == target)?;
            let mut views = tab.layout.views().iter();
            let view = views.find(|v| v.buffer_id == buffer.id)?;
            Some((index, view.id, buffer.id))
        });
        if let Some((index, view, buffer)) = location {
            self.tab_manager.set_active_tab_index_clamped(index);
            self.tab_manager.tabs.as_mut_slice()[index].activate_view(view);
            if let Some(node) = action.node {
                crate::app::app_state::workspace::mutation::navigate_text_history(
                    self, buffer, node, true,
                );
            }
            self.tab_manager.mark_session_dirty();
            crate::app::app_state::workspace::request_focus_for_view(self, view);
            if let Some(selection) = &action.select {
                super::search_state::closed::select(self, view, selection);
            }
        }
    }

    fn queue_restored_source_checks(&mut self) {
        let cold = self
            .tab_manager
            .cold_session_tabs()
            .contains_key(&self.tab_manager.active_tab_index);
        if cold {
            return;
        }
        let actions = self.tab_manager.active_tab_mut().map_or_default(|tab| {
            tab.buffers_mut()
                .filter_map(|buffer| {
                    if !std::mem::take(&mut buffer.pending_source_check) {
                        return None;
                    }
                    super::PendingReloadBufferAction::new(
                        buffer,
                        super::PendingReloadMode::ObserveDiskChange,
                    )
                })
                .collect::<Vec<_>>()
        });
        for action in actions {
            self.queue_background_path_loads(
                vec![action.expected_path.clone()],
                PendingBackgroundAction::ReloadBuffer(action),
            );
        }
    }

    pub(crate) fn poll_background_io(&mut self, ctx: &egui::Context) {
        self.state.background_io.tx.bind_repaint(ctx);
        self.queue_restored_source_checks();
        self.drain_background_io_results();
        if let Some(store) = self.state.persistence.session_store.opened_chunk_store() {
            store.bind_repaint(ctx);
            if self.state.background_io.bound_store_epoch != Some(store.epoch().id) {
                self.apply_history_budget_to_open_buffers();
                self.state.background_io.bound_store_epoch = Some(store.epoch().id);
            }
        }
        self.queue_text_preparations_if_needed();

        session_manager::poll_close_intents(self);
        if self.state.background_io.preparations_pending {
            ctx.request_repaint_after(BACKGROUND_IO_POLL_INTERVAL);
        }
        if !self.state.persistence.close_queue.is_empty()
            && !self.state.persistence.close_in_flight
            && !self.state.background_io.has_pending_persist()
        {
            ctx.request_repaint();
        }
    }

    /// Returns true when another batch may be queued.
    pub(crate) fn drain_background_io_results(&mut self) -> bool {
        FileController::apply_late_file_checks(self);
        // One look at the open files serves every file this batch opens.
        let mut open_files = OpenFileAliases::default();
        for _ in 0..64 {
            let Ok(result) = self.state.background_io.rx.try_recv() else {
                return false;
            };
            if matches!(result, BackgroundIoResult::PathSaved { .. }) {
                // A save puts a new file in the place of the open one.
                open_files = OpenFileAliases::default();
            }
            self.apply_background_io_result_among(result, &mut open_files);
        }
        // Continue a burst next frame so input gets a turn between batches.
        self.state.background_io.tx.notify_repaint();
        true
    }

    /// Best-effort wait for callers that only need to give background work a turn.
    /// Use the timeout-returning variant when actual completion must be established.
    pub(crate) fn wait_for_background_io_idle(&mut self) {
        let _ = self.wait_for_background_io_idle_timeout(Duration::from_secs(1));
    }

    /// Returns false if work is still pending at the deadline, never a false completion.
    #[must_use]
    pub(crate) fn wait_for_background_io_idle_timeout(&mut self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let batch_exhausted = self.drain_background_io_results();
            session_manager::poll_close_intents(self);
            self.queue_restored_source_checks();
            self.queue_text_preparations_if_needed();
            if self.background_io_idle() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            if batch_exhausted {
                continue;
            }
            std::thread::sleep(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(5)),
            );
        }
    }

    fn queue_text_preparations_if_needed(&mut self) {
        if self.state.background_io.preparations_pending
            || self
                .tab_manager
                .active_tab()
                .is_some_and(|t| t.active_buffer().is_preparing_text())
        {
            self.queue_text_preparations();
        }
    }

    fn background_io_idle(&self) -> bool {
        !self.state.background_io.has_pending_background_actions()
            && !self.state.background_io.preparations_pending
            && self.state.background_io.saved_text_checks.is_empty()
            && !self.state.persistence.close_in_flight
            && self.state.persistence.close_queue.is_empty()
    }

    /// Remove the pending action for `request_id` when it is of the `expected`
    /// kind; a pending action of another kind is removed and recorded as a mismatch.
    fn take_pending_action(
        &mut self,
        request_id: u64,
        expected: PendingActionKind,
    ) -> Option<PendingBackgroundAction> {
        let action = self
            .state
            .background_io
            .remove_pending_background_action(request_id)?;
        let actual = action.kind();
        if actual == expected {
            Some(action)
        } else {
            record_background_result_mismatch(request_id, expected, Some(actual));
            None
        }
    }

    /// Applies a result that arrived on its own.
    pub(super) fn apply_background_io_result(&mut self, result: BackgroundIoResult) {
        self.apply_background_io_result_among(result, &mut OpenFileAliases::default());
    }

    /// Applies one of the results of a turn, which share `open_files`.
    fn apply_background_io_result_among(
        &mut self,
        result: BackgroundIoResult,
        open_files: &mut OpenFileAliases,
    ) {
        match result {
            BackgroundIoResult::TextPrepared {
                request_id,
                buffer_id,
                result,
            } => self.apply_text_prepared(request_id, buffer_id, result),
            BackgroundIoResult::RetainedReopened { request_id, result } => {
                self.apply_retained_reopened_result(request_id, result);
            }
            BackgroundIoResult::PathsLoaded {
                request_id,
                results,
                is_partial,
            } => self.apply_paths_loaded_result(request_id, (results, is_partial), open_files),
            BackgroundIoResult::ColdFileShellsBuilt {
                request_id,
                shells,
                selected_path,
            } => {
                self.apply_cold_file_shells_built_result(request_id, shells, selected_path);
            }
            BackgroundIoResult::PathSaved {
                request_id,
                path,
                disk_state,
                saved,
                result,
            } => self.apply_path_saved_result(request_id, path, disk_state, saved, result),
            BackgroundIoResult::SessionRestored { request_id, result } => {
                self.apply_session_restored_result(request_id, result);
            }
            BackgroundIoResult::SessionRestoreStarted {
                request_id,
                active_tab_index,
                active_surface,
            } => {
                self.apply_session_restore_started_result(
                    request_id,
                    active_tab_index,
                    active_surface,
                );
            }
            BackgroundIoResult::SessionTabRestored {
                request_id,
                tab_index,
                cold_session_tab,
                tab,
            } => {
                self.apply_session_tab_restored_result(
                    request_id,
                    tab_index,
                    cold_session_tab,
                    *tab,
                );
            }
            BackgroundIoResult::SessionTabHydrated {
                request_id,
                tab_index,
                result,
            } => {
                self.apply_session_tab_hydrated_result(request_id, tab_index, result);
            }
            BackgroundIoResult::SessionPersisted { request_id, result } => {
                self.apply_session_persisted_result(request_id, result);
            }
            BackgroundIoResult::TextMetadataRefreshed {
                request_id,
                buffer_id,
                revision,
                result,
            } => {
                self.apply_text_metadata_refreshed_result(request_id, buffer_id, revision, result);
            }
            BackgroundIoResult::EncodingComplianceRefreshed {
                request_id,
                buffer_id,
                revision,
                result,
            } => {
                self.apply_encoding_compliance_refreshed_result(
                    request_id, buffer_id, revision, result,
                );
            }
            BackgroundIoResult::LinesCompared {
                buffer_id,
                revision,
                reloaded,
                disk_digest,
                result,
            } => self.apply_lines_compared(buffer_id, revision, (reloaded, disk_digest), result),
            BackgroundIoResult::SavedTextCompared { buffer_id, same } => {
                self.apply_saved_text_compared(buffer_id, same);
            }
            BackgroundIoResult::WordsCounted { words } => self.apply_words_counted(words),
            BackgroundIoResult::MarkdownFencesScanned {
                buffer_id,
                batch,
                outstanding,
            } => self.apply_scanned_fences(buffer_id, *batch, outstanding),
        }
    }

    fn apply_scanned_fences(
        &mut self,
        buffer_id: u64,
        batch: crate::app::domain::markdown::FenceScanBatch,
        outstanding: OutstandingFenceBatch,
    ) {
        self.apply_markdown_fence_batch(buffer_id, batch);
        // The lane may step its scans again once enough are applied.
        drop(outstanding);
    }

    fn apply_cold_file_shells_built_result(
        &mut self,
        request_id: u64,
        shells: Vec<ColdFileShellResult>,
        selected_path: Option<std::path::PathBuf>,
    ) {
        match self
            .state
            .background_io
            .remove_pending_background_action(request_id)
        {
            Some(PendingBackgroundAction::OpenTabs(action)) => {
                FileController::apply_async_cold_file_shells_result(
                    self,
                    action,
                    shells,
                    selected_path.as_deref(),
                );
            }
            Some(action) => record_background_result_mismatch(
                request_id,
                PendingActionKind::OpenTabs,
                Some(action.kind()),
            ),
            None => {
                record_background_result_mismatch(request_id, PendingActionKind::OpenTabs, None);
            }
        }
    }

    fn apply_paths_loaded_result(
        &mut self,
        request_id: u64,
        (results, is_partial): (Vec<LoadedPathResult>, bool),
        open_files: &mut OpenFileAliases,
    ) {
        for result in &results {
            self.state.background_io.prune_path_imports(&result.path);
        }
        if is_partial {
            self.apply_partial_paths_loaded_result(request_id, results, open_files);
            return;
        }

        match self
            .state
            .background_io
            .remove_pending_background_action(request_id)
        {
            Some(PendingBackgroundAction::OpenTabs(action)) => {
                FileController::apply_async_open_tabs_result(self, open_files, action, results);
            }
            Some(PendingBackgroundAction::OpenHere(action)) => {
                FileController::apply_async_open_here_result(self, action, results);
            }
            Some(
                PendingBackgroundAction::ReloadBuffer(action)
                | PendingBackgroundAction::ReopenWithEncoding(action),
            ) => {
                FileController::apply_async_reload_buffer_result(self, action, results);
            }
            Some(
                action @ (PendingBackgroundAction::SavePath(_)
                | PendingBackgroundAction::PrepareText
                | PendingBackgroundAction::ReopenRetained(_)
                | PendingBackgroundAction::StartupRestore(_)
                | PendingBackgroundAction::HydrateSessionTab(_)
                | PendingBackgroundAction::PersistSession(_)
                | PendingBackgroundAction::RefreshTextMetadata(_)
                | PendingBackgroundAction::RefreshEncodingCompliance(_)),
            ) => record_background_result_mismatch(
                request_id,
                PendingActionKind::OpenTabs,
                Some(action.kind()),
            ),
            None => {}
        }
    }

    fn apply_path_saved_result(
        &mut self,
        request_id: u64,
        path: PathBuf,
        disk_state: Option<crate::app::domain::DiskFileState>,
        saved: Option<crate::app::domain::buffer::SavedText>,
        result: Result<(), SaveError>,
    ) {
        let Some(PendingBackgroundAction::SavePath(action)) =
            self.take_pending_action(request_id, PendingActionKind::SavePath)
        else {
            return;
        };
        FileController::apply_async_save_result(self, action, path, disk_state, saved, result);
    }

    fn apply_partial_paths_loaded_result(
        &mut self,
        request_id: u64,
        results: Vec<LoadedPathResult>,
        open_files: &mut OpenFileAliases,
    ) {
        let Some(PendingBackgroundAction::OpenTabs(action)) = self
            .state
            .background_io
            .pending_background_action_mut(request_id)
        else {
            return;
        };

        let mut summary = std::mem::take(&mut action.accumulator);
        for loaded in results {
            FileController::process_open_tab_result(self, open_files, &mut summary, loaded);
        }
        if let Some(PendingBackgroundAction::OpenTabs(action)) = self
            .state
            .background_io
            .pending_background_action_mut(request_id)
        {
            action.accumulator = summary;
        }
    }

    fn apply_session_restored_result(
        &mut self,
        request_id: u64,
        result: Result<Option<RestoredSession>, String>,
    ) {
        let Some(PendingBackgroundAction::StartupRestore(action)) =
            self.take_pending_action(request_id, PendingActionKind::StartupRestore)
        else {
            return;
        };
        self.apply_runtime_startup_restore_result(action, result);
    }

    fn apply_session_restore_started_result(
        &mut self,
        request_id: u64,
        active_tab_index: usize,
        active_surface: crate::app::services::session_store::SessionActiveSurface,
    ) {
        {
            let Some(PendingBackgroundAction::StartupRestore(_)) = self
                .state
                .background_io
                .pending_background_action_mut(request_id)
            else {
                return;
            };
        };
        if !self.tab_manager.tabs.as_slice().is_empty() {
            self.tab_manager
                .set_active_tab_index_clamped(active_tab_index);
        }
        session_manager::apply_restored_active_surface(self, active_surface);
    }

    fn apply_session_tab_restored_result(
        &mut self,
        request_id: u64,
        tab_index: usize,
        cold_session_tab: Option<crate::app::services::session_store::ColdSessionTab>,
        tab: WorkspaceTab,
    ) {
        let Some(PendingBackgroundAction::StartupRestore(action)) = self
            .state
            .background_io
            .pending_background_action_mut(request_id)
        else {
            return;
        };
        let tab = (tab, cold_session_tab);
        let tabs = &mut self.tab_manager;
        let first = action.streamed.is_empty();
        let installed = tabs.install_streamed_tab(&mut action.streamed, tab_index, tab);
        if first && action.streamed.keeps_active_tab() {
            // The keys go on to the tab they went to.
            crate::app::app_state::workspace::request_focus_for_active_view(self);
            self.tab_manager.mark_session_dirty();
        }
        let Some(installed) = installed else {
            // Its files are open already.
            return;
        };
        crate::app::app_state::workspace::ensure_active_tab_slot_selected(self);
        workspace_restore_conflict::refresh_restored_tab(self, installed);
        crate::app::app_state::search_runtime::mark_search_dirty(self);
    }

    fn apply_session_tab_hydrated_result(
        &mut self,
        request_id: u64,
        _tab_index: usize,
        result: RestoredTabResult,
    ) {
        let Some(PendingBackgroundAction::HydrateSessionTab(action)) =
            self.take_pending_action(request_id, PendingActionKind::HydrateSessionTab)
        else {
            return;
        };
        if action.progressive && self.hydration_waits_for_closes() {
            return;
        }
        if let Some((tab, restore_status)) = self.restored_tab_or_report(result) {
            let index = self.find_cold_session_tab_index(&action.expected_buffer_ids);
            if let Some(index) = index {
                self.install_hydrated_tabs(vec![(index, *tab, restore_status)]);
                self.finish_shown_tab(&action.expected_buffer_ids);
            } else {
                self.ask_again_for_shown_tab(&action.expected_buffer_ids);
            }
        } else {
            self.give_up_on_shown_tab(&action.expected_buffer_ids);
            // It is tried again when it is asked for, the others go on.
            let unread = &mut self.state.background_io.unread_documents;
            unread.extend(action.expected_buffer_ids);
        }
        if action.progressive {
            self.queue_next_progressive_session_hydration();
        }
    }

    fn apply_session_persisted_result(&mut self, request_id: u64, result: Result<(), String>) {
        let Some(PendingBackgroundAction::PersistSession(action)) =
            self.take_pending_action(request_id, PendingActionKind::PersistSession)
        else {
            return;
        };
        if action.close.is_some() {
            self.state.persistence.close_in_flight = false;
        }
        match result {
            Ok(()) => {
                session_manager::acknowledge_capture(self, &action.acknowledgement);
                self.state.persistence.last_session_persist = Instant::now();
                self.state.persistence.save_failed_at = None;
                if let Some(close) = action.close {
                    session_manager::finish_close(self, &close);
                }
                session_manager::poll_close_intents(self);
            }
            Err(error) => {
                let blocked = self.state.persistence.session_store.writes_blocked();
                self.state.persistence.save_failed_at = Some(Instant::now());
                if blocked && let Some(close) = action.close {
                    session_manager::close_in_memory(self, close);
                }
                session_manager::poll_close_intents(self);
                diagnostics::record_background_failure(
                    "session_persist_result",
                    "app_state::background_io",
                    &error,
                    [("request_id", request_id.to_string())],
                );
                self.tab_manager.mark_session_dirty();
                self.state.status.report_session_save_failed(error);
            }
        }
    }

    fn apply_text_metadata_refreshed_result(
        &mut self,
        request_id: u64,
        buffer_id: u64,
        revision: u64,
        result: Result<
            (
                crate::app::domain::buffer::BufferLength,
                usize,
                crate::app::domain::TextArtifactSummary,
                crate::app::domain::TextFormatMetadata,
            ),
            String,
        >,
    ) {
        let Some(PendingBackgroundAction::RefreshTextMetadata(_)) =
            self.take_pending_action(request_id, PendingActionKind::RefreshTextMetadata)
        else {
            return;
        };
        if let Ok((_length, _line_count, artifact_summary, format)) = result
            && let Some(buffer) = self.tab_manager.buffer_by_id_mut(buffer_id)
        {
            buffer.apply_text_metadata_refresh(revision, artifact_summary, format);
        }
    }

    fn apply_encoding_compliance_refreshed_result(
        &mut self,
        request_id: u64,
        buffer_id: u64,
        revision: u64,
        result: Result<Option<bool>, String>,
    ) {
        let Some(PendingBackgroundAction::RefreshEncodingCompliance(check)) =
            self.take_pending_action(request_id, PendingActionKind::RefreshEncodingCompliance)
        else {
            return;
        };
        let has_non_compliant_characters = match result {
            // Superseded, or never queued: the buffer stays stale, and the
            // status bar queues the check for its current text next frame.
            Ok(None) => return,
            Ok(answer) => answer,
            Err(_) => None,
        };
        if let Some(buffer) = self.tab_manager.buffer_by_id_mut(buffer_id)
            && check.answers_for(buffer)
        {
            buffer.apply_encoding_compliance_refresh(revision, has_non_compliant_characters);
        }
    }

    fn apply_runtime_startup_restore_result(
        &mut self,
        action: PendingStartupRestoreAction,
        result: Result<Option<RestoredSession>, String>,
    ) {
        let restored_session = match result {
            Ok(Some(restored)) if !action.streamed.is_empty() => {
                self.finish_streamed_session_restore(&action.streamed, restored);
                true
            }
            Ok(Some(restored)) => {
                session_manager::apply_restored_session(self, restored);
                true
            }
            Ok(None) => false,
            Err(error) => {
                if !action.streamed.is_empty() {
                    // The tabs that came through stay, checked like any others.
                    let tabs = &mut self.tab_manager;
                    tabs.settle_restored_tabs(&action.streamed, None);
                }
                self.state.persistence.session_restore_failed = true;
                diagnostics::record_background_failure(
                    "session_restore_result",
                    "app_state::background_io",
                    &error,
                    std::iter::empty(),
                );
                self.state.status.report_startup_restore_failed(error);
                self.state.dialogs.status_history.open();
                false
            }
        };
        self.finish_startup(
            action.startup_options,
            restored_session,
            super::startup_state::StartupExecution::Background,
        );
        if restored_session {
            self.queue_next_progressive_session_hydration();
        }
    }

    /// Streamed tabs are already installed; put them back in saved order and
    /// restore the saved focus.
    fn finish_streamed_session_restore(
        &mut self,
        streamed: &StreamedTabs,
        restored: RestoredSession,
    ) {
        self.tab_manager
            .settle_restored_tabs(streamed, Some(restored.active_tab_index));
        if !streamed.keeps_active_tab() {
            session_manager::apply_restored_active_surface(self, restored.active_surface);
        }
        self.tab_manager.evict_inactive_tab_state();
        if let Some(status) = restored.restore_status {
            self.apply_session_restore_status(status);
        }
    }

    fn restored_tab_or_report(
        &mut self,
        result: RestoredTabResult,
    ) -> Option<(Box<WorkspaceTab>, Option<RestoreStatus>)> {
        result
            .inspect_err(|error| self.state.status.report_session_restore_failed(error))
            .ok()
    }

    pub(crate) fn hydrate_tab_if_needed(&mut self, index: usize) -> bool {
        self.tab_manager.cold_session_tabs().contains_key(&index) && self.load_tabs(&[index])
    }

    /// Loads those of the tabs at `indices` whose content is still only in the
    /// store. If one cannot be read, that is reported, none is installed and
    /// this returns false.
    pub(crate) fn load_tabs(&mut self, indices: &[usize]) -> bool {
        let mut loaded = Vec::new();
        for &index in indices {
            let Some(unloaded) = self.tab_manager.cold_session_tabs().get(&index) else {
                continue;
            };
            let store = &self.state.persistence.session_store;
            match store.restore_cold_session_tab(unloaded.clone()) {
                Ok((tab, status)) => loaded.push((index, tab, status)),
                Err(error) => {
                    self.state.status.report_session_restore_failed(error);
                    return false;
                }
            }
        }
        loaded.is_empty() || self.install_hydrated_tabs(loaded)
    }

    fn install_hydrated_tabs(
        &mut self,
        loaded: Vec<(usize, WorkspaceTab, Option<RestoreStatus>)>,
    ) -> bool {
        let mut documents = Vec::with_capacity(loaded.len());
        let (tabs, statuses): (Vec<_>, Vec<_>) = loaded
            .into_iter()
            .map(|(index, tab, status)| {
                documents.push(tab.active_buffer().id);
                ((index, tab), status)
            })
            .unzip();
        let all_kept = self.tab_manager.replace_restored_tabs(tabs);
        for status in statuses.into_iter().flatten() {
            self.apply_session_restore_status(status);
        }
        for document in documents {
            if let Some((index, _)) = self.tab_manager.buffer_location(document) {
                workspace_restore_conflict::refresh_restored_tab(self, index);
            }
        }
        crate::app::app_state::search_runtime::mark_search_dirty(self);
        all_kept
    }

    fn find_cold_session_tab_index(
        &self,
        expected_buffer_ids: &[crate::app::domain::BufferId],
    ) -> Option<usize> {
        let unloaded = self.tab_manager.cold_session_tabs();
        expected_buffer_ids.iter().find_map(|&buffer| {
            let (index, _) = self.tab_manager.buffer_location(buffer)?;
            let holds = unloaded.get(&index)?.buffer_ids();
            holds
                .eq(expected_buffer_ids.iter().copied())
                .then_some(index)
        })
    }

    fn apply_session_restore_status(&mut self, status: RestoreStatus) {
        match status.level {
            crate::app::services::session_store::RestoreStatusLevel::Info => {
                self.state.status.set_info_status_in_domain(
                    crate::app::app_state::StatusDomain::Session,
                    status.message,
                );
            }
            crate::app::services::session_store::RestoreStatusLevel::Warning => {
                self.state.status.set_warning_status_in_domain(
                    crate::app::app_state::StatusDomain::Session,
                    status.message,
                );
            }
        }
    }
}

fn cold_session_tab_buffer_ids(
    tab: &crate::app::services::session_store::ColdSessionTab,
) -> Vec<crate::app::domain::BufferId> {
    tab.buffer_ids().collect()
}

fn record_background_result_mismatch(
    request_id: u64,
    expected: PendingActionKind,
    actual: Option<PendingActionKind>,
) {
    diagnostics::record_background_failure(
        "background_result_mismatch",
        "app_state::background_io",
        format!("Background result for request {request_id} expected {expected:?}, got {actual:?}"),
        [
            ("request_id", request_id.to_string()),
            ("expected", format!("{expected:?}")),
            ("actual", format!("{actual:?}")),
        ],
    );
}

pub(super) fn record_background_send_error(error: &BackgroundIoSendError) {
    diagnostics::record_background_failure(
        "background_send",
        "app_state::background_io",
        format!(
            "Background I/O request '{}' could not be queued: {}",
            error.request_kind(),
            error.reason()
        ),
        [
            ("lane", error.lane_name().to_owned()),
            ("reason", error.reason().to_owned()),
            ("request_kind", error.request_kind().to_owned()),
        ],
    );
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod polling_profile {
    use super::PendingBackgroundAction;
    use eframe::egui;
    use std::time::Duration;
    #[test]
    #[ignore = "manual performance measurement"]
    fn pending_io_repaint_schedule() {
        let root = tempfile::tempdir().unwrap();
        let mut app = crate::app::app_state::test_support::test_app(root.path());
        assert!(app.wait_for_background_io_idle_timeout(Duration::from_secs(10)));
        app.state
            .background_io
            .pending_background_actions
            .insert(u64::MAX, PendingBackgroundAction::PrepareText);
        let ctx = egui::Context::default();
        let mut short_delays = 0;
        let mut final_delay = Duration::ZERO;
        for index in 0..8 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                app.poll_background_io(ui.ctx());
            });
            final_delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            output.textures_delta.clear();
            if index >= 2 && final_delay <= Duration::from_millis(16) {
                short_delays += 1;
            }
        }
        println!(
            "pending_io_schedule observed_passes=6 polling_requests={short_delays} final_delay={final_delay:?}"
        );
        app.state
            .background_io
            .pending_background_actions
            .remove(&u64::MAX);
    }
}
