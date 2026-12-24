//! Restoring a saved session as the app does at startup: shells stream in from
//! the store, each is installed by the background result handler, and every
//! unloaded tab is then loaded one at a time. The store-level restore probes
//! never reach that handler, which is where the work per tab lands on the UI
//! thread.
use super::fixtures::{FileSet, write_files};
use super::workflows::render_app;
use crate::ScratchpadApp;
use crate::app::domain::{BufferState, WorkspaceTab};
use crate::app::services::file_service::FileService;
use crate::app::services::session_store::SessionStore;
use crate::app::services::settings_store::SettingsStore;
use crate::app::startup::StartupOptions;
use eframe::{App, egui};
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};

const BYTES_PER_TAB: usize = 1024;

/// What the saved tabs hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoredTabs {
    /// Text that was never saved to a file.
    Untitled,
    /// Unchanged files on disk.
    Files(FileSet),
}

impl RestoredTabs {
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Untitled => "untitled",
            Self::Files(FileSet::Distinct) => "files",
            Self::Files(FileSet::HardLinked) => "files_hard_linked",
        }
    }
}

/// `count` tabs over untitled text or over real files in `root`, as opening
/// the files would leave them.
#[must_use]
pub fn restorable_tabs(root: &Path, count: usize, tabs: RestoredTabs) -> Vec<WorkspaceTab> {
    let RestoredTabs::Files(set) = tabs else {
        return super::support::build_tabs(count, BYTES_PER_TAB);
    };
    write_files(root, count, BYTES_PER_TAB, set)
        .iter()
        .map(|path| WorkspaceTab::new(opened_file(path)))
        .collect()
}

fn opened_file(path: &Path) -> BufferState {
    let content = FileService::read_file(path).expect("read a restorable file");
    FileService::build_buffer_from_file_content(
        path,
        content,
        FileService::read_disk_state(path).ok(),
    )
}

/// UI-thread time of a restore, and when each stage of it was reached.
#[derive(Default)]
pub(super) struct RestoreProgress {
    ui_ns: u128,
    longest_frame_ns: u128,
    frames: usize,
    first_visible_ns: Option<u128>,
    installed_ns: Option<u128>,
    pub(super) loaded_ns: Option<u128>,
}

/// Saves `count` tabs, starts an app over that session and drives its frames
/// until every tab is loaded or `limit` has passed. A frame here is the app's
/// logic pass, which applies background results; the first one that has the
/// active tab's text is also drawn. Tabs in the report count what was in
/// place at the end, so a run cut off by the limit says how far it got.
#[must_use]
pub fn run_session_restore_profile(count: usize, tabs: RestoredTabs, limit: Duration) -> Value {
    let root = tempfile::tempdir().expect("session restore root");
    let files = root.path().join("files");
    let session = root.path().join("session");
    {
        let saved = restorable_tabs(&files, count, tabs);
        SessionStore::new(session.clone())
            .persist(&saved, 0, 16.0, false)
            .expect("save the session to restore");
    }
    let ctx = egui::Context::default();
    let started = Instant::now();
    let mut app = ScratchpadApp::with_stores_and_runtime_startup(
        SessionStore::new(session),
        SettingsStore::new(root.path().join("settings")),
        StartupOptions::default(),
    );
    app.set_session_persist_on_drop(false);
    crate::app::app_state::prepare_context_before_first_frame(&mut app, &ctx);
    let progress = drive_restore(&mut app, &ctx, started, limit);
    let unloaded = app.tab_manager.cold_session_tabs().len();
    json!({"tabs":count,"fixture":tabs.id(),"timed_out":progress.loaded_ns.is_none(),
        "limit_ms":limit.as_millis(),"frames":progress.frames,"ui_thread_ns":progress.ui_ns,
        "longest_frame_ns":progress.longest_frame_ns,"first_visible_ns":progress.first_visible_ns,
        "all_shells_installed_ns":progress.installed_ns,"last_tab_loaded_ns":progress.loaded_ns,
        "installed_tabs":app.tab_manager.tabs.len(),"unloaded_tabs":unloaded})
}

pub(super) fn drive_restore(
    app: &mut ScratchpadApp,
    ctx: &egui::Context,
    started: Instant,
    limit: Duration,
) -> RestoreProgress {
    let mut progress = RestoreProgress::default();
    while progress.loaded_ns.is_none() && started.elapsed() < limit {
        let frame = Instant::now();
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| {
            App::logic(app, ctx, &mut eframe::Frame::_new_kittest());
        });
        progress.record(app, ctx, started, frame.elapsed().as_nanos());
        std::thread::sleep(Duration::from_millis(1));
    }
    progress
}

impl RestoreProgress {
    fn record(
        &mut self,
        app: &mut ScratchpadApp,
        ctx: &egui::Context,
        started: Instant,
        frame_ns: u128,
    ) {
        self.frames += 1;
        self.ui_ns += frame_ns;
        self.longest_frame_ns = self.longest_frame_ns.max(frame_ns);
        let now = || Some(started.elapsed().as_nanos());
        if self.first_visible_ns.is_none() && active_text_is_loaded(app) {
            render_app(app, ctx);
            self.first_visible_ns = now();
        }
        let pending = app.startup_restore_pending();
        if self.installed_ns.is_none() && !pending {
            self.installed_ns = now();
        }
        if !pending
            && app.tab_manager.cold_session_tabs().is_empty()
            && !app.state.background_io.has_pending_background_actions()
        {
            self.loaded_ns = now();
        }
    }
}

fn active_text_is_loaded(app: &ScratchpadApp) -> bool {
    let manager = &app.tab_manager;
    !manager
        .cold_session_tabs()
        .contains_key(&manager.active_tab_index)
        && manager
            .active_tab()
            .is_some_and(|tab| tab.active_buffer().document().piece_tree().len_bytes() > 0)
}

#[cfg(test)]
mod tests {
    use super::{FileSet, RestoredTabs, run_session_restore_profile};
    use std::time::Duration;

    #[test]
    fn a_restore_is_reported_complete_only_with_every_tab_loaded() {
        for (tabs, installed) in [
            (RestoredTabs::Untitled, 6),
            (RestoredTabs::Files(FileSet::Distinct), 6),
        ] {
            let report = run_session_restore_profile(6, tabs, Duration::from_secs(20));
            assert_eq!(report["timed_out"], false, "{report}");
            assert_eq!(report["installed_tabs"], installed, "{report}");
            assert_eq!(report["unloaded_tabs"], 0, "{report}");
            let at = |stage: &str| report[stage].as_u64().unwrap();
            assert!(at("first_visible_ns") <= at("last_tab_loaded_ns"));
            assert!(at("all_shells_installed_ns") <= at("last_tab_loaded_ns"));
            assert!(at("longest_frame_ns") <= at("ui_thread_ns"));
        }
        let cut_off = run_session_restore_profile(6, RestoredTabs::Untitled, Duration::ZERO);
        assert_eq!(cut_off["timed_out"], true, "{cut_off}");
        assert!(cut_off["last_tab_loaded_ns"].is_null());
    }
}
