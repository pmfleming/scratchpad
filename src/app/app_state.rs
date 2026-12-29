use crate::app::CanonicalPathKey;
use crate::app::domain::{BufferId, SplitAxis, TabManager};
use crate::app::fonts::EditorFontSelection;
use crate::app::services::instance_broker::{BrokerInbox, LaunchRequest};
use crate::app::services::session_store::SessionStore;
use crate::app::services::settings_store::{AppSettings, RecentlyClosedFile, SettingsStore};
use crate::app::shortcut_keymap::InvalidShortcutOverride;
use crate::app::startup::StartupOptions;
use eframe::egui;
use search_state::SearchState;
use std::collections::{HashSet, VecDeque};
use std::fmt::Display;
use std::path::PathBuf;
use std::time::{Duration, Instant};

mod background_io;
mod chrome_state;
mod dialog_state;
mod file_watch;
mod focus_state;
pub(crate) mod frame;
mod instance_broker;
#[cfg(test)]
mod lifecycle_tests;
pub(crate) mod markdown_fences;
pub(crate) mod note_titles;
mod runtime_state;
pub(crate) mod save_deltas;
pub(crate) mod saved_text_checks;
pub(crate) mod search_state;
pub(crate) mod settings_state;
mod startup_state;
pub(crate) mod tab_characters;
pub(crate) mod tab_names;
#[cfg(test)]
pub(crate) mod test_support;
mod types;
mod window_lifecycle;
pub(crate) mod word_counts;
pub(crate) mod workspace;

pub(crate) use chrome_state::ChromeState;
pub(crate) use dialog_state::{DialogState, EncodingMode, StatusFilter};
pub(crate) use focus_state::FocusState;
pub use frame::prepare_context_before_first_frame;
pub(crate) use runtime_state::{
    BackgroundIoState, FileWatchState, OpenFileDialogState, WaitedFiles,
};
pub(crate) use search_state::{
    SearchFocusTarget, SearchFreshness, SearchProgress, SearchReplaceAvailability,
    SearchResultEntry, SearchResultGroup, SearchScope, SearchScopeOrigin, SearchStatus,
    api as search_controller, profile_snapshot_search, profile_snapshot_search_controlled,
    replace as search_replace, runtime as search_runtime, visual as search_visual,
};
pub(crate) use settings_state::mutators as settings_controller;
pub(crate) use types::{
    AppSurface, CloseAfterSave, DeferredSave, PendingActionKind, PendingBackgroundAction,
    PendingEncodingComplianceAction, PendingOpenHereAction, PendingOpenTabsAction,
    PendingReloadBufferAction, PendingReloadMode, PendingRetainedOpenAction, PendingSavePathAction,
    PendingSessionHydrationAction, PendingSessionPersistAction, PendingStartupRestoreAction,
    PendingTabContextMenu, PendingTextMetadataAction, TabRenameState,
};
use workspace::WorkspaceSelectionState;
pub(crate) use workspace::lifecycle as workspace_controller;

pub(crate) const SESSION_SNAPSHOT_INTERVAL: Duration = Duration::from_secs(1);
const CHROME_TRANSITION_FRAMES: u8 = 2;
const STATUS_HISTORY_LIMIT: usize = 100;
pub(crate) const RECENTLY_CLOSED_FILE_LIMIT: usize = 10;

#[derive(Clone, Debug)]
pub(crate) struct StatusMessage {
    pub(crate) id: u64,
    pub(crate) severity: StatusSeverity,
    pub(crate) domain: StatusDomain,
    pub(crate) text: String,
    pub(crate) detail: Option<String>,
    /// Unix seconds when the message was posted.
    pub(crate) time: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusSeverity {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusDomain {
    File,
    Disk,
    Search,
    Settings,
    Session,
    Encoding,
    History,
    Layout,
}

#[derive(Default)]
pub(crate) struct StatusState {
    pub(crate) current: Option<StatusMessage>,
    pub(crate) history: VecDeque<StatusMessage>,
    pub(crate) next_id: u64,
    /// Messages with a smaller id have been shown in the Status panel.
    pub(crate) seen_until: u64,
}

pub struct ScratchpadApp {
    pub(crate) tab_manager: TabManager,
    pub(crate) state: ScratchpadAppState,
}

pub(crate) struct AppPersistenceState {
    pub(crate) storage: crate::app::services::session_manager::StorageStatus,
    pub(crate) settings_store: SettingsStore,
    pub(crate) session_store: SessionStore,
    pub(crate) persist_session_on_drop: bool,
    // A failed restore leaves a fallback/partial workspace, never an authoritative session.
    pub(crate) session_restore_failed: bool,
    pub(crate) close_queue: VecDeque<crate::app::services::session_manager::CloseAfterPersist>,
    pub(crate) close_in_flight: bool,
    pub(crate) session_reset: Option<crate::app::services::session_manager::PendingSessionReset>,
    // "Start new session" was chosen and waits for current file operations.
    pub(crate) session_start_requested: bool,
    pub(crate) pending_closed_tabs: Vec<crate::app::services::session_store::CapturedClosedTab>,
    pub(crate) pending_activity: Vec<crate::app::services::session_store::activity::ActivityEvent>,
    pub(crate) pending_history_forgets: std::collections::HashMap<String, u64>,
    pub(crate) last_session_persist: Instant,
    /// When a save failed last, since one succeeded.
    pub(crate) save_failed_at: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct WindowRuntimeState {
    pub(crate) close_in_progress: bool,
    pub(crate) exit_after_input: bool,
    pub(crate) saves_before_exit: frame::SavesBeforeExit,
    /// When a close was stopped because the settings could not be saved.
    pub(crate) settings_stopped_exit: Option<Instant>,
    pub(crate) empty_workspace_exit_attempted: bool,
    pub(crate) lifecycle: window_lifecycle::WindowLifecycle,
    // Include lifecycle work in frame timings after splitting logic from UI.
    frame_started_at: Option<Instant>,
    pub(crate) current_title: Option<String>,
    pub(crate) overflow_popup_open: bool,
    pub(crate) applied_editor_font: Option<EditorFontSelection>,
    pub(crate) applied_theme_preference: Option<egui::ThemePreference>,
}

// Stop adding new impl ScratchpadApp blocks except for top-level orchestration.
// New feature code should take the narrow dependency it needs, not &mut ScratchpadApp.
pub(crate) struct ScratchpadAppState {
    pub(crate) app_settings: AppSettings,
    pub(crate) status: StatusState,
    pub(crate) focus: FocusState,
    pub(crate) dialogs: DialogState,
    pub(crate) persistence: AppPersistenceState,
    pub(crate) user_manual_path: PathBuf,
    pub(crate) window: WindowRuntimeState,
    pub(crate) chrome: ChromeState,
    pub(crate) settings_tab_index: usize,
    pub(crate) pending_settings_toml_refresh: Option<BufferId>,
    pub(crate) search_state: SearchState,
    pub(crate) workspace_selection: WorkspaceSelectionState,
    pub(crate) pending_open_file_paths: HashSet<CanonicalPathKey>,
    pub(crate) cancelled_loading_previews: HashSet<std::path::PathBuf>,
    pub(crate) pending_open_file_dialog: Option<OpenFileDialogState>,
    pub(crate) pending_save_dialog: Option<crate::app::services::file_controller::SaveDialogState>,
    /// Views Save All has yet to save; it resumes when the save dialog closes.
    pub(crate) save_all_remaining: Vec<crate::app::domain::ViewId>,
    /// Documents of the closing tab whose changes were given up, each as it
    /// was then.
    pub(crate) discarded_on_close: Vec<(BufferId, crate::app::domain::buffer::DocumentRevision)>,
    /// The Settings folder picker for the save folder.
    pub(crate) pending_save_folder_dialog: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    pub(crate) recently_closed_files: VecDeque<RecentlyClosedFile>,
    pub(crate) workspace_reflow_axis: SplitAxis,
    pub(crate) settings_preview_quote_index: usize,
    pub(crate) background_io: BackgroundIoState,
    pub(crate) file_watch: FileWatchState,
    pub(crate) note_titles: note_titles::NoteTitles,
    pub(crate) broker_inbox: Option<BrokerInbox>,
    pub(crate) deferred_launch_requests: VecDeque<LaunchRequest>,
}

impl Default for ScratchpadApp {
    fn default() -> Self {
        Self::with_session_store_and_startup(SessionStore::default(), StartupOptions::default())
    }
}

impl eframe::App for ScratchpadApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        self.intercept_bulk_text_input(ctx, input);
        let viewport = input.viewport();
        log::trace!(target: "scratchpad::window",
            "input focused={:?} minimized={:?} occluded={:?} maximized={:?} size={:?} events={}",
            viewport.focused, viewport.minimized, viewport.occluded, viewport.maximized,
            input.screen_rect.map(|rect| rect.size()), input.events.len());
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.state.window.frame_started_at = Some(Instant::now());
        log::trace!(target: "scratchpad::window", "logic pass={} visible={:?}",
            ctx.cumulative_pass_nr(), ctx.input(|i| i.viewport().visible()));
        frame::update_logic(self, ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        log::trace!(target: "scratchpad::window", "ui begin pass={}", ctx.cumulative_pass_nr());
        if self.state.window.close_in_progress {
            return;
        }

        let frame_started_at = self
            .state
            .window
            .frame_started_at
            .take()
            .unwrap_or_else(Instant::now);
        frame::prepare_frame(self, &ctx);
        frame::render_frame(self, ui, &ctx);
        crate::app::capacity_metrics::record_frame(frame_started_at.elapsed());
        log::trace!(target: "scratchpad::window", "ui end pass={} elapsed={:?}",
            ctx.cumulative_pass_nr(), frame_started_at.elapsed());
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let color = self.state.app_settings.editor_background_color();
        [
            f32::from(color.r()) / 255.0,
            f32::from(color.g()) / 255.0,
            f32::from(color.b()) / 255.0,
            f32::from(color.a()) / 255.0,
        ]
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}

impl Drop for ScratchpadApp {
    fn drop(&mut self) {
        if self.state.persistence.persist_session_on_drop {
            let _ = crate::app::services::session_manager::persist_session_now(self);
        }
    }
}

impl StatusState {
    /// True when an error arrived after the Status panel was last shown.
    pub(crate) fn has_unseen_errors(&self) -> bool {
        self.history
            .iter()
            .any(|status| status.severity == StatusSeverity::Error && status.id >= self.seen_until)
    }

    pub(crate) fn mark_seen(&mut self) {
        self.seen_until = self.next_id;
    }

    pub(crate) fn set_info_status_in_domain(
        &mut self,
        domain: StatusDomain,
        message: impl Into<String>,
    ) {
        self.set_status(StatusSeverity::Info, domain, message, None);
    }

    pub(crate) fn set_warning_status_in_domain(
        &mut self,
        domain: StatusDomain,
        message: impl Into<String>,
    ) {
        self.set_status(StatusSeverity::Warning, domain, message, None);
    }

    pub(crate) fn set_error_status_in_domain(
        &mut self,
        domain: StatusDomain,
        message: impl Into<String>,
    ) {
        self.set_status(StatusSeverity::Error, domain, message, None);
    }

    pub(crate) fn set_status_with_detail(
        &mut self,
        severity: StatusSeverity,
        domain: StatusDomain,
        message: impl Into<String>,
        detail: impl Into<String>,
    ) {
        self.set_status(severity, domain, message, Some(detail.into()));
    }

    pub(crate) fn report_session_save_failed(&mut self, error: impl Display) {
        self.set_status_with_detail(
            StatusSeverity::Error,
            StatusDomain::Session,
            "Could not save your session.",
            error.to_string(),
        );
    }

    pub(crate) fn report_startup_restore_failed(&mut self, error: impl Display) {
        self.set_status_with_detail(
            StatusSeverity::Error,
            StatusDomain::Session,
            "Could not restore your previous session. Start a new session to resume session saving.",
            error.to_string(),
        );
    }

    pub(crate) fn report_session_restore_failed(&mut self, error: impl Display) {
        self.set_status_with_detail(
            StatusSeverity::Error,
            StatusDomain::Session,
            "Could not restore your previous session.",
            error.to_string(),
        );
    }

    pub(crate) fn report_settings_load_failed(&mut self, error: impl Display) {
        self.set_status_with_detail(
            StatusSeverity::Warning,
            StatusDomain::Settings,
            "Could not load your settings. Defaults are in use.",
            error.to_string(),
        );
    }

    pub(crate) fn report_settings_save_failed(&mut self, error: impl Display) {
        self.set_status_with_detail(
            StatusSeverity::Error,
            StatusDomain::Settings,
            "Could not save your settings.",
            error.to_string(),
        );
    }

    pub(crate) fn report_settings_toml_parse_failed(&mut self, error: impl Display) {
        self.set_status_with_detail(
            StatusSeverity::Warning,
            StatusDomain::Settings,
            "Could not apply settings.toml.",
            error.to_string(),
        );
    }

    pub(crate) fn report_invalid_shortcut_overrides(
        &mut self,
        invalid: &[InvalidShortcutOverride],
    ) {
        let message = if invalid.len() == 1 {
            "A shortcut override was ignored; using the default binding."
        } else {
            "Some shortcut overrides were ignored; using default bindings."
        };
        let detail = invalid
            .iter()
            .map(|binding| format!("{} = {:?}", binding.action_key, binding.raw))
            .collect::<Vec<_>>()
            .join("\n");
        self.set_status_with_detail(
            StatusSeverity::Warning,
            StatusDomain::Settings,
            message,
            detail,
        );
    }

    pub(crate) fn report_search_results_stale_for_replace(&mut self) {
        self.set_error_status_in_domain(
            StatusDomain::Search,
            "Search results changed. Run search again before replacing.",
        );
    }

    pub(crate) fn report_save_failed(&mut self, error: impl Display) {
        self.set_status_with_detail(
            StatusSeverity::Error,
            StatusDomain::Disk,
            "Could not save this file.",
            error.to_string(),
        );
    }

    pub(crate) fn clear_current(&mut self) {
        self.current = None;
    }

    fn set_status(
        &mut self,
        severity: StatusSeverity,
        domain: StatusDomain,
        message: impl Into<String>,
        detail: Option<String>,
    ) {
        let status = StatusMessage {
            id: self.next_id,
            severity,
            domain,
            text: message.into(),
            detail,
            time: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or_default(|d| d.as_secs()),
        };
        self.next_id = self.next_id.saturating_add(1);
        self.current = Some(status.clone());
        self.history.push_back(status);
        while self.history.len() > STATUS_HISTORY_LIMIT {
            self.history.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{STATUS_HISTORY_LIMIT, ScratchpadApp, StatusDomain, StatusSeverity, StatusState};

    fn current_text(status: &StatusState) -> Option<(&str, Option<&str>)> {
        status
            .current
            .as_ref()
            .map(|current| (current.text.as_str(), current.detail.as_deref()))
    }

    #[test]
    fn status_setters_preserve_severity_and_push_history() {
        let mut status = StatusState::default();
        let cases = [
            (StatusSeverity::Info, "Saved."),
            (StatusSeverity::Warning, "Changed on disk."),
            (StatusSeverity::Error, "Could not save."),
        ];
        for (count, (severity, message)) in cases.into_iter().enumerate() {
            match severity {
                StatusSeverity::Info => {
                    status.set_info_status_in_domain(StatusDomain::Disk, message);
                }
                StatusSeverity::Warning => {
                    status.set_warning_status_in_domain(StatusDomain::Disk, message);
                }
                StatusSeverity::Error => {
                    status.set_error_status_in_domain(StatusDomain::Disk, message);
                }
            }
            assert_eq!(status.current.as_ref().map(|s| s.severity), Some(severity));
            assert_eq!(current_text(&status), Some((message, None)));
            assert_eq!(status.history.len(), count + 1);
            assert_eq!(status.history[count].text, message);
        }
    }

    #[test]
    fn status_history_is_capped() {
        let mut status = StatusState::default();
        for index in 0..(STATUS_HISTORY_LIMIT + 5) {
            status.set_info_status_in_domain(StatusDomain::Disk, format!("Message {index}."));
        }

        assert_eq!(status.history.len(), STATUS_HISTORY_LIMIT);
        assert_eq!(status.history.front().map(|status| status.id), Some(5));
        assert_eq!(
            status.history.back().map(|status| status.id),
            Some((STATUS_HISTORY_LIMIT + 4) as u64)
        );
    }

    #[test]
    fn clearing_current_status_keeps_history() {
        let mut app = ScratchpadApp::default();
        app.state.status = StatusState::default();
        app.state
            .status
            .set_error_status_in_domain(StatusDomain::Disk, "Could not save.");

        crate::app::app_state::workspace::clear_status_message(&mut app);

        assert!(app.state.status.current.is_none());
        assert_eq!(app.state.status.history.len(), 1);
        assert_eq!(app.state.status.history[0].text, "Could not save.");
    }

    #[test]
    fn common_status_helpers_keep_raw_errors_in_detail_and_avoid_fragile_vocabulary() {
        const FRAGILE_TEXT: [&str; 7] = [
            "file(s)",
            "tab(s)",
            "conflict(s)",
            "1 files",
            "1 tabs",
            "1 conflicts",
            "Control characters detected: Control characters detected",
        ];
        let cases: [(fn(&mut StatusState), _, _); 3] = [
            (
                |s| s.report_session_save_failed("access denied"),
                "Could not save your session.",
                Some("access denied"),
            ),
            (
                |s| s.report_settings_toml_parse_failed("expected key"),
                "Could not apply settings.toml.",
                Some("expected key"),
            ),
            (
                StatusState::report_search_results_stale_for_replace,
                "Search results changed. Run search again before replacing.",
                None,
            ),
        ];
        let mut status = StatusState::default();
        for (report, text, detail) in cases {
            report(&mut status);
            assert_eq!(current_text(&status), Some((text, detail)));
            assert!(FRAGILE_TEXT.iter().all(|fragile| !text.contains(fragile)));
        }
    }
}
