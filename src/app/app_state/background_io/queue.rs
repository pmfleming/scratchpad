use super::{
    BackgroundIoRequest, PathBuf, PathLoadRequest, PendingBackgroundAction,
    PendingEncodingComplianceAction, PendingOpenTabsAction, PendingSavePathAction,
    PendingSessionHydrationAction, PendingSessionPersistAction, PendingStartupRestoreAction,
    PendingTextMetadataAction, ScratchpadApp, SessionPersistRequest, StartupOptions,
    cold_session_tab_buffer_ids, record_background_send_error,
};
use crate::app::domain::{DocumentSnapshot, TextFormatMetadata};
use crate::app::services::file_service::ChosenEncoding;
use crate::app::services::session_store::ReopenBatch;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

impl ScratchpadApp {
    pub(crate) fn queue_retained_open(
        &mut self,
        target: crate::app::services::session_store::RetainedTarget,
        document: Option<String>,
        node: Option<u64>,
    ) {
        self.queue_retained_open_then(target, document, node, None);
    }

    /// Opens a stored document and selects a match in it.
    pub(crate) fn queue_retained_open_at(
        &mut self,
        target: crate::app::services::session_store::RetainedTarget,
        document: Option<String>,
        select: crate::app::app_state::search_state::closed::ClosedSelection,
    ) {
        self.queue_retained_open_then(target, document, None, Some(select));
    }

    fn queue_retained_open_then(
        &mut self,
        target: crate::app::services::session_store::RetainedTarget,
        document: Option<String>,
        node: Option<u64>,
        select: Option<crate::app::app_state::search_state::closed::ClosedSelection>,
    ) {
        let store = self.state.persistence.session_store.clone();
        let request_id = self.state.background_io.allocate_background_request_id();
        let claimed = self
            .tab_manager
            .tabs
            .as_slice()
            .iter()
            .flat_map(|tab| tab.buffers())
            .filter_map(|buffer| buffer.path_key.clone())
            .collect();
        self.state.background_io.insert_pending_background_action(
            request_id,
            PendingBackgroundAction::ReopenRetained(
                crate::app::app_state::PendingRetainedOpenAction {
                    expected_epoch: store.history_epoch(),
                    document,
                    node,
                    select,
                },
            ),
        );
        let request = BackgroundIoRequest::ReopenRetained {
            request_id,
            session_store: store,
            target,
            claimed,
        };
        self.send_background_request(request);
    }

    /// Keeps at most one encoding check per buffer on the analysis lane. Each
    /// check reads the whole document, so while the user types a check for an
    /// older revision is marked superseded (it stops at its next span and
    /// reports no answer) and the check for the latest revision is queued
    /// once that one has come back, on the next frame that still needs it.
    pub(crate) fn queue_active_buffer_encoding_compliance_refresh(&mut self) {
        let Some(buffer) = self
            .tab_manager
            .active_tab()
            .map(crate::app::domain::WorkspaceTab::active_buffer)
            .filter(|buffer| buffer.encoding_compliance_refresh_needed())
        else {
            return;
        };
        let (buffer_id, revision) = (buffer.id, buffer.document_revision());
        if let Some(pending) = self
            .state
            .background_io
            .pending_encoding_compliance_refresh(buffer_id)
        {
            if !pending.answers_for(buffer) {
                pending.superseded.store(true, Ordering::Release);
            }
            return;
        }
        let (snapshot, format) = (buffer.document_snapshot(), buffer.format.clone());
        self.queue_background_encoding_compliance_refresh(buffer_id, revision, snapshot, format);
    }

    fn reload_preparation_base(
        &self,
        action: &PendingBackgroundAction,
    ) -> Option<(
        crate::app::domain::BufferState,
        Option<crate::app::domain::PieceSource>,
    )> {
        let (PendingBackgroundAction::ReloadBuffer(load)
        | PendingBackgroundAction::ReopenWithEncoding(load)) = action
        else {
            return None;
        };
        let original = self.tab_manager.buffer_by_id(load.buffer_id)?;
        let mut buffer = original.clone();
        buffer.prepared_history_base = Some(original.document().history_token());
        let source = match load.mode {
            crate::app::app_state::PendingReloadMode::ObserveDiskChange => {
                Some(crate::app::domain::PieceSource::External)
            }
            crate::app::app_state::PendingReloadMode::ReopenWithEncoding => {
                Some(crate::app::domain::PieceSource::Load)
            }
            crate::app::app_state::PendingReloadMode::ExplicitReload => None,
        };
        Some((buffer, source))
    }
    pub(crate) fn queue_background_path_loads(
        &mut self,
        paths: Vec<PathBuf>,
        action: PendingBackgroundAction,
    ) {
        self.queue_background_path_loads_inner(paths, action, false);
    }

    /// Queue a multi-path load that streams individual results back as each
    /// file finishes loading. The action stays in `pending_background_actions`
    /// across multiple `PathsLoaded { is_partial: true }` deliveries; it is
    /// removed when the final `is_partial: false` arrives.
    pub(crate) fn queue_background_path_loads_streaming(
        &mut self,
        paths: Vec<PathBuf>,
        action: PendingBackgroundAction,
    ) {
        self.queue_background_path_loads_inner(paths, action, true);
    }

    fn queue_background_path_loads_inner(
        &mut self,
        paths: Vec<PathBuf>,
        mut action: PendingBackgroundAction,
        streaming: bool,
    ) {
        if paths.is_empty() {
            return;
        }
        if let PendingBackgroundAction::ReloadBuffer(load) = &mut action {
            load.expected_epoch = self.state.persistence.session_store.history_epoch();
        }
        let leaf = self.path_load_leaf(&action, paths.len());
        let base = self.reload_preparation_base(&action);
        let or_new = match &action {
            PendingBackgroundAction::OpenTabs(open) => open.or_new,
            PendingBackgroundAction::OpenHere(open) => open.or_new,
            _ => false,
        };
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state
            .background_io
            .insert_pending_background_action(request_id, action);
        let store = self.state.persistence.session_store.opened_chunk_store();
        let requests = paths
            .into_iter()
            .map(|path| {
                let mut request = leaf.request(path);
                if or_new {
                    request = PathLoadRequest::OrNew(Box::new(request));
                }
                if let Some((base, source)) = &base {
                    request = PathLoadRequest::Reconcile {
                        base: Box::new(base.clone()),
                        source: *source,
                        materialized_only: true,
                        request: Box::new(request),
                    };
                }
                if let Some(store) = &store {
                    request = PathLoadRequest::Bound {
                        store: store.clone(),
                        request: Box::new(request),
                    };
                }
                let cancelled = self
                    .state
                    .background_io
                    .register_path_import(request.path());
                PathLoadRequest::Cancelable {
                    cancelled,
                    request: Box::new(request),
                }
            })
            .collect();
        let request = BackgroundIoRequest::LoadPaths {
            request_id,
            requests,
            streaming,
        };
        self.send_background_request(request);
    }

    /// Opens go through retained history while the session store accepts
    /// writes; the buffers already claiming a path (not loading previews) are
    /// collected once and shared by every request of the batch.
    fn path_load_leaf(&self, action: &PendingBackgroundAction, paths: usize) -> PathLoadLeaf {
        use crate::app::app_state::PendingReloadMode;
        if let PendingBackgroundAction::ReloadBuffer(load) = action {
            let observe = load.mode == PendingReloadMode::ObserveDiskChange;
            return PathLoadLeaf::Observed {
                materialize: load.materialize_replacement
                    || load.mode == PendingReloadMode::ExplicitReload,
                observed_digest: if observe {
                    load.expected_observed_digest.clone()
                } else {
                    None
                },
                encoding: self
                    .tab_manager
                    .buffer_by_id(load.buffer_id)
                    .and_then(|buffer| ChosenEncoding::of(&buffer.format)),
            };
        }
        let persistence = &self.state.persistence;
        if persistence.session_restore_failed
            || !matches!(
                action,
                PendingBackgroundAction::OpenTabs(_) | PendingBackgroundAction::OpenHere(_)
            )
            || persistence.session_store.writes_blocked()
        {
            return PathLoadLeaf::Standard;
        }
        let claimed = self
            .tab_manager
            .tabs
            .as_slice()
            .iter()
            .flat_map(|t| t.buffers())
            .filter(|b| !b.is_loading_preview)
            .filter_map(|b| b.path_key.clone())
            .collect();
        PathLoadLeaf::Retained(Arc::new(ReopenBatch::new(
            persistence.session_store.clone(),
            claimed,
            paths,
        )))
    }

    pub(crate) fn queue_background_cold_file_shells(
        &mut self,
        paths: Vec<PathBuf>,
        open: PendingOpenTabsAction,
    ) {
        if paths.is_empty() {
            return;
        }
        let or_new = open.or_new;
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state
            .background_io
            .insert_pending_background_action(request_id, PendingBackgroundAction::OpenTabs(open));
        let request = BackgroundIoRequest::BuildColdFileShells {
            request_id,
            paths,
            session_store: self.state.persistence.session_store.clone(),
            or_new,
        };
        self.send_background_request(request);
    }

    pub(crate) fn queue_background_path_load_with_encoding(
        &mut self,
        path: PathBuf,
        encoding_name: String,
        action: PendingBackgroundAction,
    ) {
        let base = self.reload_preparation_base(&action);
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state
            .background_io
            .insert_pending_background_action(request_id, action);

        let request = PathLoadRequest::WithEncoding {
            path,
            encoding_name,
        };
        let request = match base {
            Some((base, source)) => PathLoadRequest::Reconcile {
                base: Box::new(base),
                source,
                materialized_only: false,
                request: Box::new(request),
            },
            None => request,
        };
        let request = BackgroundIoRequest::LoadPaths {
            request_id,
            requests: vec![request],
            streaming: false,
        };
        self.send_background_request(request);
    }

    pub(crate) fn queue_background_path_save(
        &mut self,
        path: PathBuf,
        snapshot: crate::app::domain::DocumentSnapshot,
        format: crate::app::domain::TextFormatMetadata,
        action: PendingSavePathAction,
        expected: crate::app::services::file_service::ExpectedFile,
    ) -> bool {
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state.background_io.insert_pending_background_action(
            request_id,
            PendingBackgroundAction::SavePath(action),
        );

        let request = BackgroundIoRequest::SavePath {
            request_id,
            path,
            snapshot,
            format,
            expected,
        };
        self.send_background_request(request)
    }

    pub(crate) fn queue_background_session_restore(&mut self, startup_options: StartupOptions) {
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state.background_io.insert_pending_background_action(
            request_id,
            PendingBackgroundAction::StartupRestore(PendingStartupRestoreAction::new(
                startup_options,
            )),
        );

        let request = BackgroundIoRequest::RestoreSession {
            request_id,
            session_store: self.state.persistence.session_store.clone(),
        };
        self.send_background_request(request);
    }

    /// A tab that is loaded while its close is being saved looks changed, and
    /// would stay open. So loading waits for closes.
    pub(crate) fn hydration_waits_for_closes(&mut self) -> bool {
        let persistence = &self.state.persistence;
        let closing = persistence.close_in_flight || !persistence.close_queue.is_empty();
        self.state.background_io.hydration_waits |= closing;
        closing
    }

    /// Goes on with loading the tabs after the closes it waited for.
    pub(crate) fn resume_progressive_session_hydration(&mut self) {
        if std::mem::take(&mut self.state.background_io.hydration_waits) {
            self.queue_next_progressive_session_hydration();
        }
    }

    /// Goes on with loading the tabs whose text is still only in the store.
    /// False once they are loaded, but for those that cannot be read.
    pub(crate) fn keep_loading_tabs(&mut self) -> bool {
        if self.tab_manager.cold_session_tabs().is_empty() {
            return false;
        }
        self.queue_next_progressive_session_hydration();
        let background = &self.state.background_io;
        background.has_pending_session_hydration() || background.hydration_waits
    }

    pub(crate) fn queue_next_progressive_session_hydration(&mut self) {
        if self.state.background_io.is_loading_tabs() || self.hydration_waits_for_closes() {
            return;
        }

        let active_tab_index = self.tab_manager.active_tab_index;
        let unread = &self.state.background_io.unread_documents;
        let Some((tab_index, cold_session_tab)) = self
            .tab_manager
            .cold_session_tabs()
            .iter()
            .filter(|(index, _)| !self.tab_manager.tabs[**index].text_is_coming())
            .filter(|(_, tab)| {
                unread.is_empty() || !tab.buffer_ids().any(|buffer| unread.contains(&buffer))
            })
            .min_by_key(|(index, _)| index.abs_diff(active_tab_index))
            .map(|(index, tab)| (*index, tab.clone()))
        else {
            return;
        };

        self.queue_session_tab_hydration(tab_index, cold_session_tab);
    }

    fn queue_session_tab_hydration(
        &mut self,
        tab_index: usize,
        cold_session_tab: crate::app::services::session_store::ColdSessionTab,
    ) {
        let expected_buffer_ids = cold_session_tab_buffer_ids(&cold_session_tab);
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state.background_io.insert_pending_background_action(
            request_id,
            PendingBackgroundAction::HydrateSessionTab(PendingSessionHydrationAction {
                progressive: true,
                expected_buffer_ids,
            }),
        );

        let request = BackgroundIoRequest::HydrateSessionTab {
            request_id,
            session_store: self.state.persistence.session_store.clone(),
            tab_index,
            cold_session_tab,
        };
        self.send_background_request(request);
    }

    pub(crate) fn queue_background_session_persist(&mut self, request: SessionPersistRequest) {
        self.queue_session_persist_with_close(request, None);
    }
    pub(crate) fn queue_background_session_close(
        &mut self,
        request: SessionPersistRequest,
        close: crate::app::services::session_manager::CloseBatch,
    ) {
        self.queue_session_persist_with_close(request, Some(close));
    }
    fn queue_session_persist_with_close(
        &mut self,
        request: SessionPersistRequest,
        close: Option<crate::app::services::session_manager::CloseBatch>,
    ) {
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state.background_io.insert_pending_background_action(
            request_id,
            PendingBackgroundAction::PersistSession(PendingSessionPersistAction {
                close,
                acknowledgement: request.acknowledgement(),
            }),
        );

        let request = BackgroundIoRequest::PersistSession {
            request_id,
            session_store: self.state.persistence.session_store.clone(),
            request,
        };
        self.send_background_request(request);
    }

    pub(crate) fn queue_background_text_metadata_refresh(
        &mut self,
        buffer_id: u64,
        revision: u64,
        snapshot: DocumentSnapshot,
        format: TextFormatMetadata,
    ) {
        if self
            .state
            .background_io
            .has_pending_text_metadata_refresh(buffer_id, revision)
        {
            return;
        }
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state.background_io.insert_pending_background_action(
            request_id,
            PendingBackgroundAction::RefreshTextMetadata(PendingTextMetadataAction {
                buffer_id,
                revision,
            }),
        );
        self.send_background_request(BackgroundIoRequest::RefreshTextMetadata {
            request_id,
            buffer_id,
            revision,
            snapshot,
            format,
        });
    }

    /// Queues an encoding check; the caller has made sure none is pending for
    /// the buffer.
    fn queue_background_encoding_compliance_refresh(
        &mut self,
        buffer_id: u64,
        revision: u64,
        snapshot: DocumentSnapshot,
        format: TextFormatMetadata,
    ) {
        let superseded = Arc::new(AtomicBool::new(false));
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state.background_io.insert_pending_background_action(
            request_id,
            PendingBackgroundAction::RefreshEncodingCompliance(PendingEncodingComplianceAction {
                buffer_id,
                revision,
                encoding_name: format.encoding_name.clone(),
                superseded: Arc::clone(&superseded),
            }),
        );
        self.send_background_request(BackgroundIoRequest::RefreshEncodingCompliance {
            request_id,
            buffer_id,
            revision,
            snapshot,
            format,
            superseded,
        });
    }

    /// Queues `request`, or applies its unavailable result when it cannot be queued.
    fn send_background_request(&mut self, request: BackgroundIoRequest) -> bool {
        let Err(error) = self.state.background_io.tx.send(request) else {
            return true;
        };
        record_background_send_error(&error);
        if let Some(result) = super::fallback::unavailable_result(error.into_request()) {
            self.apply_background_io_result(result);
        }
        false
    }
}

/// The innermost request each path of one load batch starts from.
enum PathLoadLeaf {
    Standard,
    Observed {
        materialize: bool,
        observed_digest: Option<String>,
        encoding: Option<ChosenEncoding>,
    },
    Retained(Arc<ReopenBatch>),
}

impl PathLoadLeaf {
    fn request(&self, path: PathBuf) -> PathLoadRequest {
        match self {
            Self::Standard => PathLoadRequest::Standard(path),
            Self::Observed {
                materialize,
                observed_digest,
                encoding,
            } => PathLoadRequest::Observed {
                path,
                materialize: *materialize,
                observed_digest: observed_digest.clone(),
                encoding: encoding.clone(),
            },
            Self::Retained(batch) => PathLoadRequest::Retained {
                path,
                batch: Arc::clone(batch),
            },
        }
    }
}
