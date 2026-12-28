pub(crate) mod activity;
mod capture;
pub(crate) mod closed_documents;
mod database;
#[cfg(test)]
mod markdown_tests;
mod model;
mod parallel;
#[cfg(test)]
mod parity_tests;
pub(crate) mod recovery;
mod recovery_export;
mod restore;
#[cfg(test)]
mod table_view_tests;
pub(crate) mod timeline;
mod usage;
pub(crate) use usage::StorageUsage;
mod validation;

use crate::app::diagnostics;
use crate::app::domain::WorkspaceTab;
use database::{DatabaseWorker, ReadScope, StoredSession};
use futures_lite::future::block_on;
use model::{SessionBuffer, SessionManifest, SessionPaneNode, SessionTab, SessionView};
use restore::Restorer;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

pub(crate) use capture::{
    CapturedClosedTab, SessionCaptureAck, SessionPersistRequest, cold_tab_from_workspace_tab,
};
pub use database::SessionMaintenanceFixture;
pub(crate) use retained::ClosedTabInfo;
mod reopen;
mod retained;
pub(crate) use model::SessionTabParts as ColdSessionTab;
pub use model::{
    ProfiledRestoredSession, RestoreStatus, RestoreStatusLevel, RestoredSession, SESSION_VERSION,
    SessionActiveSurface, SessionPersistProfile, SessionRestoreProfile,
};
pub(crate) use reopen::{ReopenBatch, RetainedTarget};

/// One lazy database worker per store; clones share ownership and commit ordering.
#[derive(Clone)]
pub struct SessionStore {
    root: PathBuf,
    worker: Arc<OnceLock<Result<DatabaseWorker, String>>>,
    history_epoch: Arc<AtomicU64>,
    fallback: Arc<OnceLock<crate::app::services::chunk_store::ChunkStoreHandle>>,
    commit_epoch: Arc<AtomicU64>,
}
impl Default for SessionStore {
    fn default() -> Self {
        Self::new(std::env::temp_dir().join("scratchpad"))
    }
}
impl SessionStore {
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            worker: Arc::new(OnceLock::new()),
            history_epoch: Arc::new(AtomicU64::new(0)),
            fallback: Arc::new(OnceLock::new()),
            commit_epoch: Arc::new(AtomicU64::new(0)),
        }
    }
    #[must_use]
    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    /// Obtain this session's explicit text-store binding, opening its worker once.
    pub fn chunk_store_handle(
        &self,
    ) -> io::Result<crate::app::services::chunk_store::ChunkStoreHandle> {
        self.worker().map(DatabaseWorker::chunk_store)
    }

    /// Background/shutdown barrier. Paint and input must never call this.
    pub fn flush_text_chunks(&self) -> io::Result<()> {
        self.worker()?.call(|db| {
            block_on(async {
                while db.chunk_store()?.pending_bytes() > 0 {
                    db.drain_chunk_batch().await?;
                }
                Ok(())
            })
        })
    }

    pub(crate) fn set_bulk_stopped(&self, stopped: bool) {
        if let Some(store) = self.opened_chunk_store() {
            store.set_bulk_stopped(stopped);
        }
    }
    pub(crate) fn shutdown(&self) -> io::Result<()> {
        let Some(Ok(worker)) = self.worker.get() else {
            return Ok(());
        };
        worker.call(|db| {
            let store = db.chunk_store()?;
            store.close_readers();
            let result = block_on(db.checkpoint());
            if result.is_err()
                && let Some(path) = store.epoch().path()
            {
                let _ = store.epoch().reopen(&path);
            }
            result
        })
    }
    pub(crate) fn opened_chunk_store(
        &self,
    ) -> Option<crate::app::services::chunk_store::ChunkStoreHandle> {
        match self.worker.get() {
            Some(Ok(worker)) => Some(worker.chunk_store()),
            Some(Err(cause)) => Some(
                self.fallback
                    .get_or_init(|| {
                        crate::app::services::chunk_store::ChunkStoreHandle::unavailable(
                            cause.clone(),
                        )
                    })
                    .clone(),
            ),
            None => None,
        }
    }

    pub(crate) fn storage_health(&self) -> crate::app::services::chunk_store::Health {
        self.opened_chunk_store().map_or(
            crate::app::services::chunk_store::Health::Healthy,
            |store| store.health(),
        )
    }
    pub(crate) fn storage_unavailable(&self) -> bool {
        matches!(
            self.storage_health(),
            crate::app::services::chunk_store::Health::Unavailable(_)
        )
    }
    pub(crate) fn history_epoch(&self) -> u64 {
        self.history_epoch.load(Ordering::Acquire)
    }

    pub(crate) fn bind_tab(&self, tab: &mut WorkspaceTab) -> io::Result<()> {
        let store = self.chunk_store_handle()?;
        for buffer in tab.buffers_mut() {
            buffer.document_mut().set_bulk_intake(true);
            let result = buffer.document_mut().bind_store(store.clone());
            buffer.document_mut().set_bulk_intake(false);
            result?;
        }
        Ok(())
    }
    pub(crate) fn commit_epoch(&self) -> u64 {
        self.commit_epoch.load(Ordering::Acquire)
    }
    pub(crate) fn invalidate_history(&self) {
        self.history_epoch.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn start_new_session(
        &mut self,
        request: SessionPersistRequest,
    ) -> io::Result<PathBuf> {
        self.invalidate_history();
        // Retire the cached open failure or old worker, including stale clones.
        let previous = self.worker.clone();
        let worker = previous.get().and_then(|result| result.as_ref().ok());
        let (worker, backup) = database::start_new_session(&self.root, worker, request)?;
        self.worker = Arc::new(OnceLock::new());
        self.fallback = Arc::new(OnceLock::new());
        let _ = self.worker.set(Ok(worker));
        Ok(backup)
    }

    fn worker(&self) -> io::Result<&DatabaseWorker> {
        self.worker
            .get_or_init(|| {
                DatabaseWorker::open(self.root.clone()).map_err(|error| error.to_string())
            })
            .as_ref()
            .map_err(|message| io::Error::other(message.clone()))
    }
    /// Drain startup notices without opening the database or waiting for its worker.
    pub(crate) fn take_notices(&self) -> Vec<RestoreStatus> {
        match self.worker.get() {
            Some(Ok(worker)) => worker.take_notices(),
            _ => Vec::new(),
        }
    }
    /// A protection latch or cached worker-open failure cannot be retried by this
    /// store. Ordinary transaction errors remain retryable and must not discard edits.
    pub(crate) fn writes_blocked(&self) -> bool {
        match self.worker.get() {
            Some(Ok(worker)) => worker.writes_blocked(),
            Some(Err(_)) => true,
            None => false,
        }
    }
    fn read_session(&self, scope: ReadScope) -> io::Result<Option<StoredSession>> {
        self.worker()?
            .call(move |db| block_on(db.load(scope)))
            .inspect_err(|error| {
                diagnostics::record_io_error(
                    "session_database_read",
                    Some(&self.root),
                    "session_store",
                    error,
                );
            })
    }
    pub fn load(&self) -> io::Result<Option<RestoredSession>> {
        self.load_profiled().map(|result| result.restored)
    }
    pub fn load_profiled(&self) -> io::Result<ProfiledRestoredSession> {
        let start = Instant::now();
        let stored = self.read_session(ReadScope::All)?;
        let mut profile = SessionRestoreProfile {
            manifest_read_parse_ns: start.elapsed().as_nanos(),
            ..stored.as_ref().map_or_default(|s| s.profile)
        };
        let restored = stored
            .map(|stored| {
                profile.tab_count = stored.manifest.tabs.len();
                profile.buffer_count = stored
                    .manifest
                    .tabs
                    .iter()
                    .map(SessionTab::buffer_count)
                    .sum();
                let reconstruct = Instant::now();
                let restored = self.restore_guarded(stored);
                profile.restore_reconstruction_ns = reconstruct.elapsed().as_nanos();
                restored
            })
            .transpose()?
            .flatten();
        profile.total_ns = start.elapsed().as_nanos();
        Ok(ProfiledRestoredSession { restored, profile })
    }
    pub fn load_startup_visible(&self) -> io::Result<Option<RestoredSession>> {
        self.read_session(ReadScope::Active)?
            .map(|stored| self.restore_guarded(stored))
            .transpose()
            .map(Option::flatten)
    }
    fn restore_guarded(&self, stored: StoredSession) -> io::Result<Option<RestoredSession>> {
        // Content failures are quarantined by the database before reaching here.
        // An unscoped worker spawn/panic failure still protects the whole manifest.
        restore_session(stored)
            .and_then(|mut restored| {
                if let Some(session) = &mut restored {
                    for tab in &mut session.tabs {
                        self.bind_tab(tab)?;
                    }
                }
                Ok(restored)
            })
            .inspect_err(|error| {
                let reason = error.to_string();
                if let Ok(worker) = self.worker() {
                    let _ = worker.call(move |db| {
                        db.blocked = Some(reason);
                        Ok(())
                    });
                }
            })
    }
    pub(crate) fn load_streaming(
        &self,
        mut on_started: impl FnMut(usize, SessionActiveSurface) -> bool,
        mut on_tab: impl FnMut(usize, WorkspaceTab, Option<ColdSessionTab>) -> bool,
    ) -> io::Result<Option<RestoredSession>> {
        let Some(stored) = self.read_session(ReadScope::Shells)? else {
            return Ok(None);
        };
        let mut session = restored_metadata(&stored.manifest);
        if !on_started(session.active_tab_index, session.active_surface) {
            return Err(receiver_closed());
        }
        let tabs = Restorer::restore_tabs_active_first(
            stored.manifest.tabs,
            session.active_tab_index,
            &stored.quarantined,
        )?;
        if tabs.is_empty() {
            return Ok(None);
        }
        let mut summary = restore::RestoreSummary::default();
        for (index, mut tab, cold_tab, tab_summary) in tabs {
            self.bind_tab(&mut tab)?;
            summary.merge(tab_summary);
            if !on_tab(index, tab, cold_tab) {
                return Err(receiver_closed());
            }
        }
        session.restore_status = if stored.quarantined.is_empty() {
            summary.into_status()
        } else {
            let prefix = summary
                .into_status()
                .map_or_default(|status| format!("{} ", status.message));
            Some(RestoreStatus {
                level: RestoreStatusLevel::Warning,
                message: format!(
                    "{prefix}Recovery needed for {}. Open Status → Review recovery to preview text or save a recovered copy; healthy buffers still save. Original data is retained in session.db.",
                    self.recovery_items()?
                        .iter()
                        .map(|item| item.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            })
        };
        Ok(Some(session))
    }
    pub(crate) fn restore_cold_session_tab(
        &self,
        tab: ColdSessionTab,
    ) -> io::Result<(WorkspaceTab, Option<RestoreStatus>)> {
        let reopened = tab.reopened;
        let tab = if tab
            .buffers
            .iter()
            .all(|buffer| buffer.history_document.is_some())
        {
            SessionTab::from(tab)
        } else {
            self.worker()?
                .call(move |db| block_on(db.hydrate(SessionTab::from(tab))))?
        };
        if reopened {
            let mut tab = reopen::restore_reopened(tab, &[], self.opened_chunk_store())?;
            self.bind_tab(&mut tab)?;
            return Ok((tab, None));
        }
        let (mut tab, summary) = Restorer::restore_tab_with_summary(tab)?;
        self.bind_tab(&mut tab)?;
        Ok((tab, summary.into_status()))
    }
    pub(crate) fn cold_tab_from_imported(
        &self,
        tab: &WorkspaceTab,
    ) -> (WorkspaceTab, ColdSessionTab) {
        let mut cold = cold_tab_from_workspace_tab(tab);
        for metadata in &mut cold.buffers {
            metadata.history_document = tab.buffer_by_id(metadata.id).map(|b| b.document().clone());
        }
        (Restorer::cold_tab_shell(&cold), cold)
    }
    pub fn persist(
        &self,
        tabs: &[WorkspaceTab],
        active_tab_index: usize,
        font_size: f32,
        word_wrap: bool,
    ) -> io::Result<()> {
        self.persist_profiled(tabs, active_tab_index, font_size, word_wrap)
            .map(|_| ())
    }
    pub fn persist_profiled(
        &self,
        tabs: &[WorkspaceTab],
        active_tab_index: usize,
        font_size: f32,
        word_wrap: bool,
    ) -> io::Result<SessionPersistProfile> {
        let start = Instant::now();
        let request = SessionPersistRequest::capture(tabs, active_tab_index, font_size, word_wrap);
        let capture_ns = start.elapsed().as_nanos();
        let mut profile = self.persist_profiled_request(request)?;
        profile.snapshot_capture_ns = capture_ns;
        profile.total_ns = start.elapsed().as_nanos();
        Ok(profile)
    }
    pub(crate) fn persist_request(&self, request: SessionPersistRequest) -> io::Result<()> {
        let closing = !request.closed_tabs.is_empty();
        self.persist_profiled_request(request).and_then(|profile| {
            if closing && profile.total_ns == 0 {
                Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "A newer save came first; the tab was kept open",
                ))
            } else {
                Ok(())
            }
        })
    }
    fn persist_profiled_request(
        &self,
        request: SessionPersistRequest,
    ) -> io::Result<SessionPersistProfile> {
        let invalidates = !request.removed_documents.is_empty() || !request.forgotten.is_empty();
        self.worker()?
            .call(move |db| {
                let generation = request.generation;
                block_on(db.persist(request, generation))
            })
            .inspect(|profile| {
                if profile.manifest_write_ns > 0 {
                    self.commit_epoch.fetch_add(1, Ordering::AcqRel);
                    if invalidates {
                        self.invalidate_history();
                    }
                }
            })
            .inspect_err(|error| {
                diagnostics::record_io_error(
                    "session_database_commit",
                    Some(&self.root),
                    "session_store",
                    error,
                );
            })
    }
}
fn restore_session(stored: StoredSession) -> io::Result<Option<RestoredSession>> {
    let mut session = restored_metadata(&stored.manifest);
    let mut summary = restore::RestoreSummary::default();
    let restored = Restorer::restore_tabs_ordered(stored.manifest.tabs)?;
    session.tabs.reserve_exact(restored.len());
    for (tab, tab_summary) in restored {
        summary.merge(tab_summary);
        session.tabs.push(tab);
    }
    session.restore_status = summary.into_status();
    Ok((!session.tabs.is_empty()).then_some(session))
}
fn restored_metadata(manifest: &SessionManifest) -> RestoredSession {
    RestoredSession {
        tabs: Vec::new(),
        active_tab_index: manifest
            .active_tab_index
            .min(manifest.tabs.len().saturating_sub(1)),
        active_surface: manifest.active_surface,
        restore_status: None,
    }
}
fn receiver_closed() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "session restore receiver closed")
}
