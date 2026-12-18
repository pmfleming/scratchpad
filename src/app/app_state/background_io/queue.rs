use super::{
    BackgroundIoRequest, PathBuf, PathLoadRequest, PendingBackgroundAction,
    PendingEncodingComplianceAction, PendingSavePathAction, PendingSessionHydrationAction,
    PendingSessionPersistAction, PendingStartupRestoreAction, PendingTextMetadataAction,
    ScratchpadApp, SessionPersistRequest, StartupOptions, cold_session_tab_buffer_ids,
    record_background_send_error,
};
use crate::app::domain::{DocumentSnapshot, TextFormatMetadata};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

impl ScratchpadApp {
    pub(crate) fn queue_retained_open(
        &mut self,
        target: crate::app::services::session_store::RetainedTarget,
        document: Option<String>,
        node: Option<u64>,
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
        let Some((buffer_id, revision)) = self.tab_manager.active_tab().and_then(|tab| {
            let buffer = tab.active_buffer();
            buffer
                .encoding_compliance_refresh_needed()
                .then(|| (buffer.id, buffer.document_revision()))
        }) else {
            return;
        };
        if let Some(pending) = self
            .state
            .background_io
            .pending_encoding_compliance_refresh(buffer_id)
        {
            if pending.revision != revision {
                pending.superseded.store(true, Ordering::Release);
            }
            return;
        }
        let Some((snapshot, format)) = self.tab_manager.active_tab().map(|tab| {
            let buffer = tab.active_buffer();
            (buffer.document_snapshot(), buffer.format.clone())
        }) else {
            return;
        };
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
        let leaf = self.path_load_leaf(&action);
        let base = self.reload_preparation_base(&action);
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state
            .background_io
            .insert_pending_background_action(request_id, action);
        let store = self.state.persistence.session_store.opened_chunk_store();
        let requests = paths
            .into_iter()
            .map(|path| {
                let mut request = leaf.request(path);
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
    fn path_load_leaf(&self, action: &PendingBackgroundAction) -> PathLoadLeaf {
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
        let claimed: Vec<_> = self
            .tab_manager
            .tabs
            .as_slice()
            .iter()
            .flat_map(|t| t.buffers())
            .filter(|b| !b.is_loading_preview)
            .filter_map(|b| b.path_key.clone())
            .collect();
        PathLoadLeaf::Retained {
            session_store: persistence.session_store.clone(),
            claimed: if claimed.is_empty() {
                Arc::default()
            } else {
                Arc::from(claimed)
            },
        }
    }

    pub(crate) fn queue_background_cold_file_shells(
        &mut self,
        paths: Vec<PathBuf>,
        action: PendingBackgroundAction,
    ) {
        if paths.is_empty() {
            return;
        }
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state
            .background_io
            .insert_pending_background_action(request_id, action);
        let request = BackgroundIoRequest::BuildColdFileShells {
            request_id,
            paths,
            session_store: self.state.persistence.session_store.clone(),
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
        };
        self.send_background_request(request)
    }

    pub(crate) fn queue_background_session_restore(&mut self, startup_options: StartupOptions) {
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state.background_io.insert_pending_background_action(
            request_id,
            PendingBackgroundAction::StartupRestore(PendingStartupRestoreAction {
                startup_options,
                streamed_tab_count: 0,
                streamed_tab_indices: Vec::new(),
            }),
        );

        let request = BackgroundIoRequest::RestoreSession {
            request_id,
            session_store: self.state.persistence.session_store.clone(),
        };
        self.send_background_request(request);
    }

    pub(crate) fn queue_next_progressive_session_hydration(&mut self) {
        if self.state.background_io.has_pending_session_hydration() {
            return;
        }

        let active_tab_index = self.tab_manager.active_tab_index;
        let Some((tab_index, cold_session_tab)) = self
            .tab_manager
            .cold_session_tabs()
            .iter()
            .min_by_key(|(index, _)| index.abs_diff(active_tab_index))
            .map(|(index, tab)| (*index, tab.clone()))
        else {
            return;
        };

        self.queue_session_tab_hydration(tab_index, cold_session_tab, true);
    }

    pub(crate) fn queue_session_tab_hydration(
        &mut self,
        tab_index: usize,
        cold_session_tab: crate::app::services::session_store::ColdSessionTab,
        progressive: bool,
    ) {
        let expected_buffer_ids = cold_session_tab_buffer_ids(&cold_session_tab);
        let request_id = self.state.background_io.allocate_background_request_id();
        self.state.background_io.insert_pending_background_action(
            request_id,
            PendingBackgroundAction::HydrateSessionTab(PendingSessionHydrationAction {
                progressive,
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
        close: crate::app::services::session_manager::CloseAfterPersist,
    ) {
        self.queue_session_persist_with_close(request, Some(close));
    }
    fn queue_session_persist_with_close(
        &mut self,
        request: SessionPersistRequest,
        close: Option<crate::app::services::session_manager::CloseAfterPersist>,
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
    },
    Retained {
        session_store: crate::app::services::session_store::SessionStore,
        claimed: Arc<[crate::app::CanonicalPathKey]>,
    },
}

impl PathLoadLeaf {
    fn request(&self, path: PathBuf) -> PathLoadRequest {
        match self {
            Self::Standard => PathLoadRequest::Standard(path),
            Self::Observed {
                materialize,
                observed_digest,
            } => PathLoadRequest::Observed {
                path,
                materialize: *materialize,
                observed_digest: observed_digest.clone(),
            },
            Self::Retained {
                session_store,
                claimed,
            } => PathLoadRequest::Retained {
                path,
                session_store: session_store.clone(),
                claimed: Arc::clone(claimed),
            },
        }
    }
}
