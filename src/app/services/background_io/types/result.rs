use crate::app::domain::buffer::{BufferLength, SavedText};
use crate::app::domain::{
    BufferState, DiskFileState, TextArtifactSummary, TextFormatMetadata, WorkspaceTab,
};
use crate::app::services::file_service::is_changed_on_disk;
use crate::app::services::session_store::{
    ColdSessionTab, RestoreStatus, RestoredSession, SessionActiveSurface,
};
use std::path::PathBuf;

/// A restored workspace tab and the status to report for its restore.
pub(crate) type RestoredTabResult = Result<(Box<WorkspaceTab>, Option<RestoreStatus>), String>;

/// Why a file was not saved.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SaveError {
    /// The file is not the one the document was compared with; it was kept.
    ChangedOnDisk,
    Failed(String),
}

impl From<std::io::Error> for SaveError {
    fn from(error: std::io::Error) -> Self {
        if is_changed_on_disk(&error) {
            Self::ChangedOnDisk
        } else {
            Self::Failed(error.to_string())
        }
    }
}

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
        /// The text written, when it was.
        saved: Option<SavedText>,
        result: Result<(), SaveError>,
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
    /// The lines of a document at `revision` that differ from a
    /// `CompareLines` baseline.
    LinesCompared {
        buffer_id: u64,
        revision: u64,
        /// Compared with the text before a reload, not the disk file.
        reloaded: bool,
        /// The digest of the disk text compared with.
        disk_digest: Option<String>,
        result: Result<Vec<crate::app::domain::buffer::LineRun>, String>,
    },
    /// Whether a `CompareSavedText` found the saved text; `None` when it was
    /// stopped. A text that cannot be read is not the saved one.
    SavedTextCompared { buffer_id: u64, same: Option<bool> },
    /// What `CountWords` counted; `None` when it was stopped or the text could
    /// not be read. One runs at a time, so it does not say what of.
    WordsCounted { words: Option<usize> },
    /// Progress of a `ScanMarkdownFences` job; several per job.
    MarkdownFencesScanned {
        buffer_id: u64,
        batch: Box<crate::app::domain::markdown::FenceScanBatch>,
        /// Counts the batch against the lane's outstanding entries until
        /// it is dropped, applied or not.
        outstanding: OutstandingFenceBatch,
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

/// A fence scan batch on its way to the UI thread: its entries count
/// against the analysis lane's limit on outstanding entries (the lane runs
/// no scan step while that limit is reached) until this is dropped, which
/// happens once the batch has been applied or ignored.
pub(crate) struct OutstandingFenceBatch {
    counter: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    entries: usize,
}

impl OutstandingFenceBatch {
    pub(crate) fn new(
        counter: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        entries: usize,
    ) -> Self {
        counter.fetch_add(entries, std::sync::atomic::Ordering::AcqRel);
        Self { counter, entries }
    }
}

impl Drop for OutstandingFenceBatch {
    fn drop(&mut self) {
        self.counter
            .fetch_sub(self.entries, std::sync::atomic::Ordering::AcqRel);
    }
}
