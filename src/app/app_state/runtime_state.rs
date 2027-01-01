use super::{CloseAfterSave, PendingBackgroundAction};
use crate::app::FilePath;
use crate::app::diagnostics;
use crate::app::domain::BufferId;
use crate::app::platform_file::OpenFileDialogKind;
use crate::app::services::background_io::{BackgroundIoDispatcher, BackgroundIoResult};
use crate::app::services::file_checks::FileChecks;
use crate::app::services::file_watch::{FileWatchEvent, FileWatchService};
use crate::app::services::folder_places::FolderPlaces;
use crate::app::services::repaint::RepaintSignal;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

pub(crate) struct OpenFileDialogState {
    pub(crate) kind: OpenFileDialogKind,
    pub(crate) rx: Receiver<Option<Vec<PathBuf>>>,
}

pub(crate) struct BackgroundIoState {
    pub(crate) path_imports: HashMap<PathBuf, Vec<Weak<AtomicBool>>>,
    pub(crate) bound_store_epoch: Option<u64>,
    pub(crate) preparations_pending: bool,
    /// Loading the tabs one after another stopped for tabs that close.
    pub(crate) hydration_waits: bool,
    /// Documents of unloaded tabs that could not be read in the background.
    pub(crate) unread_documents: HashSet<BufferId>,
    /// How long the window waits for the text of a tab that is selected.
    pub(crate) shown_tab_patience: Duration,
    pub(crate) tx: BackgroundIoDispatcher,
    pub(crate) rx: Receiver<BackgroundIoResult>,
    pub(crate) next_request_id: u64,
    pub(crate) pending_background_actions: HashMap<u64, PendingBackgroundAction>,
    /// Empty unless Markdown is on for some document.
    pub(crate) markdown_fences: super::markdown_fences::MarkdownFenceIndexes,
    /// Empty unless unsaved changes are shown.
    pub(crate) save_deltas: super::save_deltas::SaveDeltaJobs,
    pub(crate) saved_text_checks: super::saved_text_checks::SavedTextChecks,
    /// Empty unless the word count is shown.
    pub(crate) word_counts: super::word_counts::WordCounts,
    pub(crate) file_checks: FileChecks,
}

/// Files the disk has not answered for yet.
pub(crate) struct WaitedFiles {
    pub(crate) count: usize,
    /// The file that waits longest, and since when.
    pub(crate) longest: PathBuf,
    pub(crate) since: Instant,
}

impl WaitedFiles {
    fn add(files: &mut Option<Self>, path: &Path, since: Instant) {
        let first = || Self {
            count: 0,
            longest: path.to_path_buf(),
            since,
        };
        let files = files.get_or_insert_with(first);
        files.count += 1;
        if since < files.since {
            files.longest = path.to_path_buf();
            files.since = since;
        }
    }
}

impl BackgroundIoState {
    pub(crate) fn new(tx: BackgroundIoDispatcher, rx: Receiver<BackgroundIoResult>) -> Self {
        Self {
            file_checks: FileChecks::new(tx.repaint_signal()),
            path_imports: HashMap::new(),
            bound_store_epoch: None,
            preparations_pending: false,
            hydration_waits: false,
            unread_documents: HashSet::new(),
            shown_tab_patience: super::background_io::SHOWN_TAB_PATIENCE,
            tx,
            rx,
            next_request_id: 1,
            pending_background_actions: HashMap::new(),
            markdown_fences: super::markdown_fences::MarkdownFenceIndexes::default(),
            save_deltas: super::save_deltas::SaveDeltaJobs::default(),
            saved_text_checks: HashMap::new(),
            word_counts: super::word_counts::WordCounts::default(),
        }
    }

    pub(crate) fn has_pending_background_actions(&self) -> bool {
        !self.pending_background_actions.is_empty() || self.file_checks.late().len() > 0
    }

    pub(crate) fn allocate_background_request_id(&mut self) -> u64 {
        let request_id = self.next_request_id;
        self.next_request_id = self.next_request_id.saturating_add(1);
        request_id
    }

    pub(crate) fn insert_pending_background_action(
        &mut self,
        request_id: u64,
        action: PendingBackgroundAction,
    ) {
        self.pending_background_actions.insert(request_id, action);
    }

    pub(crate) fn remove_pending_background_action(
        &mut self,
        request_id: u64,
    ) -> Option<PendingBackgroundAction> {
        self.pending_background_actions.remove(&request_id)
    }

    pub(crate) fn pending_background_action_mut(
        &mut self,
        request_id: u64,
    ) -> Option<&mut PendingBackgroundAction> {
        self.pending_background_actions.get_mut(&request_id)
    }

    fn any_pending(&self, matches: impl Fn(&PendingBackgroundAction) -> bool) -> bool {
        self.pending_background_actions.values().any(matches)
    }

    pub(crate) fn has_pending_persist(&self) -> bool {
        self.any_pending(|action| matches!(action, PendingBackgroundAction::PersistSession(_)))
    }

    pub(crate) fn has_pending_session_hydration(&self) -> bool {
        self.any_pending(|action| matches!(action, PendingBackgroundAction::HydrateSessionTab(_)))
    }

    /// Whether one of the tabs that load one after another is on its way.
    pub(crate) fn is_loading_tabs(&self) -> bool {
        self.any_pending(|action| {
            matches!(action, PendingBackgroundAction::HydrateSessionTab(tab) if tab.progressive)
        })
    }

    pub(crate) fn has_pending_retained_open(&self, document: &str) -> bool {
        self.any_pending(|action| {
            matches!(action, PendingBackgroundAction::ReopenRetained(open)
                if open.document.as_deref() == Some(document))
        })
    }

    pub(crate) fn has_pending_save_for_buffer(&self, buffer_id: BufferId) -> bool {
        self.any_pending(|action| {
            matches!(action, PendingBackgroundAction::SavePath(save) if save.buffer_id == buffer_id)
        })
    }

    /// Whether a document other than `own` is on its way to get `path`.
    pub(crate) fn is_saving_another_as(&self, path: &FilePath, own: Option<BufferId>) -> bool {
        self.any_pending(|action| {
            matches!(action, PendingBackgroundAction::SavePath(save)
                if save.update_buffer_path
                    && Some(save.buffer_id) != own
                    && FilePath::new(&save.expected_path).is_same_file(path))
        })
    }

    /// Has `close` done once the save of `buffer_id` that is queued succeeds.
    pub(crate) fn close_after_save(&mut self, buffer_id: BufferId, close: CloseAfterSave) {
        for action in self.pending_background_actions.values_mut() {
            if let PendingBackgroundAction::SavePath(save) = action
                && save.buffer_id == buffer_id
            {
                save.close = Some(close);
            }
        }
    }

    /// Whether the file of `buffer_id` is being saved, or will be once it is
    /// checked.
    pub(crate) fn is_saving_buffer(&self, buffer_id: BufferId) -> bool {
        let after_check = |action: &PendingBackgroundAction| {
            matches!(action, PendingBackgroundAction::ReloadBuffer(check)
                if check.buffer_id == buffer_id && check.resume_save.is_some())
        };
        self.has_pending_save_for_buffer(buffer_id)
            || self.any_pending(after_check)
            || self.file_checks.has_deferred_save(buffer_id)
    }

    /// Files that are being saved, or will be once they are checked.
    pub(crate) fn pending_file_saves(&self) -> usize {
        let saves = |action: &&PendingBackgroundAction| match action {
            PendingBackgroundAction::SavePath(_) => true,
            PendingBackgroundAction::ReloadBuffer(check) => check.resume_save.is_some(),
            _ => false,
        };
        let checked = self.file_checks.late().filter(|check| check.save.is_some());
        self.pending_background_actions
            .values()
            .filter(saves)
            .count()
            + checked.count()
    }

    /// The files that are being saved and those that are only being checked.
    pub(crate) fn files_waited_for(&self) -> [Option<WaitedFiles>; 2] {
        let (mut saves, mut checks) = (None, None);
        for action in self.pending_background_actions.values() {
            let (path, since) = match action {
                PendingBackgroundAction::SavePath(save) => (&save.expected_path, save.since),
                PendingBackgroundAction::ReloadBuffer(check) => match &check.resume_save {
                    Some(save) => (&check.expected_path, save.since),
                    None => continue,
                },
                _ => continue,
            };
            WaitedFiles::add(&mut saves, path, since);
        }
        for check in self.file_checks.late() {
            match &check.save {
                Some(save) => WaitedFiles::add(&mut saves, &check.path, save.since),
                None => WaitedFiles::add(&mut checks, &check.path, check.asked),
            }
        }
        [saves, checks]
    }

    pub(crate) fn has_pending_reload_for_buffer(&self, buffer_id: BufferId) -> bool {
        self.any_pending(|action| {
            matches!(action, PendingBackgroundAction::ReloadBuffer(reload)
                if reload.buffer_id == buffer_id)
        })
    }

    /// Has `save` go on once the disk was asked about its file. `false` when
    /// it is not being asked.
    pub(crate) fn defer_save_until_observed(
        &mut self,
        buffer_id: BufferId,
        save: super::DeferredSave,
    ) -> bool {
        if self.file_checks.defer_save(buffer_id, &save) {
            return true;
        }
        for action in self.pending_background_actions.values_mut() {
            if let PendingBackgroundAction::ReloadBuffer(reload) = action
                && reload.buffer_id == buffer_id
                && reload.mode == super::PendingReloadMode::ObserveDiskChange
            {
                reload.resume_save = Some(save);
                return true;
            }
        }
        false
    }

    pub(crate) fn has_pending_reopen_with_encoding_for_buffer(&self, buffer_id: BufferId) -> bool {
        self.any_pending(|action| {
            matches!(action, PendingBackgroundAction::ReopenWithEncoding(reopen)
                if reopen.buffer_id == buffer_id)
        })
    }

    pub(crate) fn has_pending_text_metadata_refresh(
        &self,
        buffer_id: BufferId,
        revision: u64,
    ) -> bool {
        self.any_pending(|action| {
            matches!(action, PendingBackgroundAction::RefreshTextMetadata(pending)
                if pending.buffer_id == buffer_id && pending.revision == revision)
        })
    }

    /// The buffer's encoding check on the analysis lane; there is at most one.
    pub(crate) fn pending_encoding_compliance_refresh(
        &self,
        buffer_id: BufferId,
    ) -> Option<&super::PendingEncodingComplianceAction> {
        self.pending_background_actions
            .values()
            .find_map(|action| match action {
                PendingBackgroundAction::RefreshEncodingCompliance(pending)
                    if pending.buffer_id == buffer_id =>
                {
                    Some(pending)
                }
                _ => None,
            })
    }

    /// Registers a cancellation token for a new background import of `path`.
    pub(crate) fn register_path_import(&mut self, path: &Path) -> Arc<AtomicBool> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let tokens = self.path_imports.entry(path.to_path_buf()).or_default();
        tokens.retain(|token| token.strong_count() > 0);
        tokens.push(Arc::downgrade(&cancelled));
        cancelled
    }

    /// Forgets tokens whose imports of `path` have finished.
    pub(crate) fn prune_path_imports(&mut self, path: &Path) {
        if let Some(tokens) = self.path_imports.get_mut(path) {
            tokens.retain(|token| token.strong_count() > 0);
            if tokens.is_empty() {
                self.path_imports.remove(path);
            }
        }
    }

    /// Asks every in-flight import of `path` to stop.
    pub(crate) fn cancel_path_imports(&mut self, path: &Path) {
        for token in self.path_imports.remove(path).into_iter().flatten() {
            if let Some(token) = token.upgrade() {
                token.store(true, Ordering::Release);
            }
        }
    }
}

pub(crate) struct FileWatchState {
    /// Wakes the window for a change on disk while nothing else happens.
    pub(super) repaint: RepaintSignal,
    pub(super) places: FolderPlaces,
    pub(super) directories: super::file_watch::WatchDirectories,
    pub(crate) file_watch_service: FileWatchService,
    pub(super) pending_file_watch_rescans: super::file_watch::PendingRescans,
}

impl Default for FileWatchState {
    fn default() -> Self {
        let repaint = RepaintSignal::default();
        let signal = repaint.clone();
        let wake = move || signal.notify_after(super::file_watch::FILE_WATCH_DEBOUNCE);
        Self {
            places: FolderPlaces::new(repaint.clone()),
            repaint,
            directories: super::file_watch::WatchDirectories::default(),
            file_watch_service: FileWatchService::new(wake),
            pending_file_watch_rescans: super::file_watch::PendingRescans::default(),
        }
    }
}

impl FileWatchState {
    pub(crate) fn set_watched_file_directories(&mut self, dirs: BTreeSet<PathBuf>) {
        self.file_watch_service.set_watched_directories(dirs);
    }

    pub(crate) fn collect_file_watch_events(&mut self, now: Instant) {
        for event in self.file_watch_service.drain_events() {
            match event {
                FileWatchEvent::DirectoryChanged(dir) => {
                    self.pending_file_watch_rescans.changed(dir, now);
                }
                FileWatchEvent::WatchError { path, message } => {
                    self.directories.invalidate();
                    diagnostics::record_warning(
                        "file_watch_unavailable",
                        path.as_deref(),
                        "app_state::file_watch",
                        message,
                    );
                }
            }
        }
    }
}
