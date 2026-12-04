use crate::app::domain::buffer::BufferLength;
use crate::app::domain::{
    BufferState, DiskFileState, TextArtifactSummary, TextFormatMetadata, WorkspaceTab,
};
use crate::app::services::session_store::{
    ColdSessionTab, RestoreStatus, RestoredSession, SessionActiveSurface,
};
use std::path::PathBuf;

/// A restored workspace tab and the status to report for its restore.
pub(crate) type RestoredTabResult = Result<(Box<WorkspaceTab>, Option<RestoreStatus>), String>;

pub(crate) enum BackgroundIoResult {
    TextPrepared {
        request_id: u64,
        buffer_id: u64,
        result: Result<Box<crate::app::domain::buffer::PreparedText>, String>,
    },
    RetainedReopened {
        request_id: u64,
        result: RestoredTabResult,
    },
    PathsLoaded {
        request_id: u64,
        results: Vec<LoadedPathResult>,
        /// When true, more `PathsLoaded` messages will follow for this
        /// `request_id`; the action stays in `pending_background_actions`.
        /// When false (terminal), the action is removed and finalized.
        is_partial: bool,
    },
    ColdFileShellsBuilt {
        request_id: u64,
        shells: Vec<ColdFileShellResult>,
        /// Fully loaded first, before building the remaining inactive shells.
        selected_path: Option<PathBuf>,
    },
    PathSaved {
        request_id: u64,
        path: PathBuf,
        disk_state: Option<DiskFileState>,
        digest: Option<String>,
        result: Result<(), String>,
    },
    SessionRestored {
        request_id: u64,
        result: Result<Option<RestoredSession>, String>,
    },
    SessionRestoreStarted {
        request_id: u64,
        active_tab_index: usize,
        active_surface: SessionActiveSurface,
    },
    SessionTabRestored {
        request_id: u64,
        tab_index: usize,
        cold_session_tab: Option<crate::app::services::session_store::ColdSessionTab>,
        tab: Box<WorkspaceTab>,
    },
    SessionTabHydrated {
        request_id: u64,
        tab_index: usize,
        result: RestoredTabResult,
    },
    SessionPersisted {
        request_id: u64,
        result: Result<(), String>,
    },
    TextMetadataRefreshed {
        request_id: u64,
        buffer_id: u64,
        revision: u64,
        result: Result<(BufferLength, usize, TextArtifactSummary, TextFormatMetadata), String>,
    },
    EncodingComplianceRefreshed {
        request_id: u64,
        buffer_id: u64,
        revision: u64,
        /// `Ok(None)`: superseded by a newer revision before it finished.
        result: Result<Option<bool>, String>,
    },
    /// Progress of a `ScanMarkdownFences` job; several per job.
    MarkdownFencesScanned {
        buffer_id: u64,
        batch: Box<crate::app::domain::markdown::FenceScanBatch>,
    },
}

pub(crate) struct ColdFileShellResult {
    pub(crate) path: PathBuf,
    pub(crate) result: Result<(WorkspaceTab, ColdSessionTab), String>,
}

pub(crate) struct LoadedPathResult {
    pub(crate) missing: bool,
    pub(crate) retained_tab: Option<WorkspaceTab>,
    pub(crate) path: PathBuf,
    pub(crate) disk_state: Option<DiskFileState>,
    pub(crate) result: Result<BufferState, String>,
}

impl LoadedPathResult {
    /// A load of `path` that failed before any disk state was observed.
    pub(crate) fn failed(path: PathBuf, error: &std::io::Error) -> Self {
        Self {
            missing: error.kind() == std::io::ErrorKind::NotFound,
            retained_tab: None,
            path,
            disk_state: None,
            result: Err(error.to_string()),
        }
    }
}
