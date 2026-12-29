use crate::app::domain::{BufferId, DiskFileState, StreamedTabs, TextFormatMetadata, ViewId};
use crate::app::services::file_controller::OpenBatchSummary;
use crate::app::startup::StartupOptions;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppSurface {
    Workspace,
    Settings,
}

pub(crate) struct TabRenameState {
    pub(crate) buffer_id: BufferId,
    pub(crate) draft: String,
    pub(crate) request_focus: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct PendingTabContextMenu {
    pub(crate) slot_index: usize,
    pub(crate) click_x: f32,
    pub(crate) click_y: f32,
    pub(crate) open: bool,
}

pub(crate) struct PendingOpenTabsAction {
    /// Streaming accumulator: filled in as individual paths arrive across
    /// multiple `PathsLoaded { is_partial: true }` messages. Finalized when
    /// the terminating `is_partial: false` message arrives.
    pub(crate) accumulator: OpenBatchSummary,
    /// Names without a file open as empty documents.
    pub(crate) or_new: bool,
}

pub(crate) struct PendingRetainedOpenAction {
    pub(crate) expected_epoch: u64,
    pub(crate) document: Option<String>,
    pub(crate) node: Option<u64>,
    /// A search match to select in the opened document.
    pub(crate) select: Option<super::search_state::closed::ClosedSelection>,
}

pub(crate) struct PendingOpenHereAction {
    pub(crate) already_here_count: usize,
    pub(crate) migrated_count: usize,
    pub(crate) failure_count: usize,
    pub(crate) anchor_view_id: Option<ViewId>,
    /// Names without a file open as empty documents.
    pub(crate) or_new: bool,
}

pub(crate) struct PendingStartupRestoreAction {
    pub(crate) startup_options: StartupOptions,
    pub(crate) streamed: StreamedTabs,
}

impl PendingStartupRestoreAction {
    pub(crate) fn new(startup_options: StartupOptions) -> Self {
        Self {
            startup_options,
            streamed: StreamedTabs::default(),
        }
    }
}

pub(crate) struct PendingSessionHydrationAction {
    pub(crate) progressive: bool,
    pub(crate) expected_buffer_ids: Vec<BufferId>,
}

pub(crate) struct PendingReloadBufferAction {
    pub(crate) materialize_replacement: bool,
    pub(crate) expected_observed_digest: Option<String>,
    pub(crate) expected_missing: bool,
    pub(crate) expected_epoch: u64,
    pub(crate) resume_save: Option<DeferredSave>,
    pub(crate) buffer_id: BufferId,
    pub(crate) expected_path: PathBuf,
    pub(crate) buffer_name: String,
    pub(crate) previous_disk_state: Option<DiskFileState>,
    pub(crate) expected_revision: crate::app::domain::buffer::DocumentRevision,
    pub(crate) mode: PendingReloadMode,
}

impl PendingReloadBufferAction {
    pub(crate) fn new(
        buffer: &crate::app::domain::BufferState,
        mode: PendingReloadMode,
    ) -> Option<Self> {
        Some(Self {
            materialize_replacement: !buffer.is_dirty,
            expected_observed_digest: buffer.observed_disk_digest.clone(),
            expected_missing: buffer.observed_disk_missing,
            expected_epoch: 0,
            resume_save: None,
            buffer_id: buffer.id,
            expected_path: buffer.path.clone()?,
            buffer_name: buffer.name.clone(),
            previous_disk_state: buffer.disk_state.clone(),
            expected_revision: buffer.document().revision_key(),
            mode,
        })
    }
}

#[derive(Clone)]
pub(crate) struct DeferredSave {
    pub(crate) encoding: Option<String>,
    /// An explicit byte order mark choice; `None` keeps the file's current one.
    pub(crate) bom: Option<bool>,
    /// The prompt this save answers.
    pub(crate) prompt: Option<crate::app::domain::PendingAction>,
    pub(crate) since: Instant,
}

/// What to close once a file is saved, as the prompt about it asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CloseAfterSave {
    /// The tab with this layout id.
    Tab(u64),
    View(ViewId),
}

pub(crate) struct PendingSavePathAction {
    pub(crate) since: Instant,
    pub(crate) buffer_id: BufferId,
    pub(crate) expected_path: PathBuf,
    pub(crate) previous_path: Option<PathBuf>,
    pub(crate) buffer_name: String,
    pub(crate) saved_revision: crate::app::domain::buffer::DocumentRevision,
    pub(crate) update_buffer_path: bool,
    pub(crate) format_override: Option<TextFormatMetadata>,
    pub(crate) close: Option<CloseAfterSave>,
}

pub(crate) struct PendingSessionPersistAction {
    pub(crate) close: Option<crate::app::services::session_manager::CloseBatch>,
    pub(crate) acknowledgement: crate::app::services::session_store::SessionCaptureAck,
}

pub(crate) struct PendingEncodingComplianceAction {
    pub(crate) buffer_id: BufferId,
    pub(crate) revision: u64,
    /// The encoding the text is checked against. Another one can be chosen
    /// without changing the text.
    pub(crate) encoding_name: String,
    /// Set once the buffer has moved past `revision` or to another encoding:
    /// the lane then stops the check at its next span instead of reading the rest of the document.
    pub(crate) superseded: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl PendingEncodingComplianceAction {
    /// Whether the check is of the text and the encoding `buffer` has now.
    pub(crate) fn answers_for(&self, buffer: &crate::app::domain::BufferState) -> bool {
        self.revision == buffer.document_revision()
            && self.encoding_name == buffer.format.encoding_name
    }
}

pub(crate) struct PendingTextMetadataAction {
    pub(crate) buffer_id: BufferId,
    pub(crate) revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PendingReloadMode {
    ObserveDiskChange,
    ExplicitReload,
    ReopenWithEncoding,
}

pub(crate) enum PendingBackgroundAction {
    PrepareText,
    ReopenRetained(PendingRetainedOpenAction),
    OpenTabs(PendingOpenTabsAction),
    OpenHere(PendingOpenHereAction),
    StartupRestore(PendingStartupRestoreAction),
    HydrateSessionTab(PendingSessionHydrationAction),
    ReloadBuffer(PendingReloadBufferAction),
    ReopenWithEncoding(PendingReloadBufferAction),
    SavePath(PendingSavePathAction),
    PersistSession(PendingSessionPersistAction),
    RefreshTextMetadata(PendingTextMetadataAction),
    RefreshEncodingCompliance(PendingEncodingComplianceAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PendingActionKind {
    PrepareText,
    ReopenRetained,
    OpenTabs,
    OpenHere,
    StartupRestore,
    HydrateSessionTab,
    ReloadBuffer,
    ReopenWithEncoding,
    SavePath,
    PersistSession,
    RefreshTextMetadata,
    RefreshEncodingCompliance,
}

impl PendingBackgroundAction {
    pub(crate) fn kind(&self) -> PendingActionKind {
        match self {
            Self::PrepareText => PendingActionKind::PrepareText,
            Self::ReopenRetained(_) => PendingActionKind::ReopenRetained,
            Self::OpenTabs(_) => PendingActionKind::OpenTabs,
            Self::OpenHere(_) => PendingActionKind::OpenHere,
            Self::StartupRestore(_) => PendingActionKind::StartupRestore,
            Self::HydrateSessionTab(_) => PendingActionKind::HydrateSessionTab,
            Self::ReloadBuffer(_) => PendingActionKind::ReloadBuffer,
            Self::ReopenWithEncoding(_) => PendingActionKind::ReopenWithEncoding,
            Self::SavePath(_) => PendingActionKind::SavePath,
            Self::PersistSession(_) => PendingActionKind::PersistSession,
            Self::RefreshTextMetadata(_) => PendingActionKind::RefreshTextMetadata,
            Self::RefreshEncodingCompliance(_) => PendingActionKind::RefreshEncodingCompliance,
        }
    }
}
