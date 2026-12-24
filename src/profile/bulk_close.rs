//! Close Others in a large session, as the tab menu does it: the closed tabs
//! are committed to the store before they leave the strip, and every one of
//! them is a closed document afterwards.
use super::session_restore::{RestoredTabs, restorable_tabs};
use super::workflows::render_app;
use crate::ScratchpadApp;
use crate::app::app_state::search_state::SearchScope;
use crate::app::capacity_metrics::capacity_metrics_snapshot;
use crate::app::domain::WorkspaceTab;
use crate::app::services::session_manager;
use crate::app::services::session_store::SessionStore;
use crate::app::services::settings_store::SettingsStore;
use crate::app::startup::StartupOptions;
use crate::app::ui::tab_strip::context_menu::close::close_other_slots;
use eframe::{App, egui};
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};

/// UI-thread time of the frames of a wait: the app's logic pass, which
/// applies background results, and the poll of the search.
#[derive(Default)]
struct Frames {
    ui_ns: u128,
    longest_ns: u128,
    count: usize,
}

impl Frames {
    /// Runs frames until `done` says so; false when `limit` came first.
    fn run_until(
        &mut self,
        app: &mut ScratchpadApp,
        ctx: &egui::Context,
        limit: Duration,
        done: impl Fn(&ScratchpadApp) -> bool,
    ) -> bool {
        let started = Instant::now();
        while !done(app) {
            if started.elapsed() > limit {
                return false;
            }
            self.time(|| {
                let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| {
                    App::logic(app, ctx, &mut eframe::Frame::_new_kittest());
                });
                app.poll_search();
            });
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }

    fn time(&mut self, run: impl FnOnce()) {
        let started = Instant::now();
        run();
        let elapsed = started.elapsed().as_nanos();
        self.ui_ns += elapsed;
        self.longest_ns = self.longest_ns.max(elapsed);
        self.count += 1;
    }
}

/// An app started on the session of `root`, and how long that took.
fn started_app(root: &Path) -> (ScratchpadApp, Duration) {
    let started = Instant::now();
    let mut app = ScratchpadApp::with_stores_and_startup(
        SessionStore::new(root.join("session")),
        SettingsStore::new(root.join("settings")),
        StartupOptions::default(),
    );
    let took = started.elapsed();
    app.set_session_persist_on_drop(false);
    (app, took)
}

fn search_is_settled(app: &ScratchpadApp) -> bool {
    let runtime = &app.state.search_state.runtime;
    !runtime.searching && !runtime.dirty
}

fn nothing_is_closing(app: &ScratchpadApp) -> bool {
    let persistence = &app.state.persistence;
    persistence.close_queue.is_empty()
        && !persistence.close_in_flight
        && !app.state.background_io.has_pending_background_actions()
}

/// Saves `count` tabs, closes all but the first with the menu's Close Others
/// and drives the app's frames until the last one is gone or `limit` has
/// passed. With `searching`, the closed documents are searched for a word none
/// of them has, once from the click on and once when all are closed. Then
/// starts on what was saved.
#[must_use]
pub fn run_bulk_close_profile(
    count: usize,
    tabs: RestoredTabs,
    searching: bool,
    limit: Duration,
) -> Value {
    let root = tempfile::tempdir().expect("bulk close root");
    let mut report = {
        let (mut app, _) = started_app(root.path());
        let tabs = restorable_tabs(&root.path().join("files"), count, tabs);
        close_others(&mut app, tabs, searching, limit)
    };
    let (app, restart) = started_app(root.path());
    report["restart_ns"] = json!(restart.as_nanos());
    report["restored_tabs"] = json!(app.tab_manager.tabs.len());
    let store = &app.state.persistence.session_store;
    let closed = store.closed_tabs().map_or(0, |closed| closed.len());
    report["reopenable_tabs"] = json!(closed);
    report["fixture"] = json!(tabs.id());
    report["tabs"] = json!(count);
    report["searching"] = json!(searching);
    report["limit_ms"] = json!(limit.as_millis());
    report
}

fn close_others(
    app: &mut ScratchpadApp,
    tabs: Vec<WorkspaceTab>,
    searching: bool,
    limit: Duration,
) -> Value {
    let ctx = egui::Context::default();
    crate::app::app_state::prepare_context_before_first_frame(app, &ctx);
    app.tab_manager.set_tabs(tabs, 0);
    session_manager::persist_session_now(app).expect("save the session to close");
    render_app(app, &ctx);
    let commits = |app: &ScratchpadApp| app.state.persistence.session_store.commit_epoch();
    let database_ns = || capacity_metrics_snapshot().background_io_session_active_ns;
    let before = (commits(app), database_ns());
    let started = Instant::now();
    let mut frames = Frames::default();
    frames.time(|| close_other_slots(app, 0));
    let click_ns = frames.ui_ns;
    if searching {
        app.open_search();
        app.set_search_scope(SearchScope::ClosedDocuments);
        app.set_search_query("zanzibar");
    }
    let finished = frames.run_until(app, &ctx, limit, nothing_is_closing);
    let mut report = json!({"timed_out":!finished,"open_tabs":app.tab_manager.tabs.len(),
        "click_ns":click_ns,"closed_ns":started.elapsed().as_nanos(),
        "ui_thread_ns":frames.ui_ns,"longest_frame_ns":frames.longest_ns,
        "frames":frames.count,"commits":commits(app) - before.0,
        "database_ns":database_ns() - before.1});
    if searching {
        report["search_beside_the_close"] = finished_search(app, &ctx, limit, started);
        app.set_search_query("zanzibars");
        report["search_after_the_close"] = finished_search(app, &ctx, limit, Instant::now());
    }
    report
}

/// Waits for the search to end; the documents it looked at, its time since
/// `started` and the frames meanwhile.
fn finished_search(
    app: &mut ScratchpadApp,
    ctx: &egui::Context,
    limit: Duration,
    started: Instant,
) -> Value {
    let mut frames = Frames::default();
    let settled = frames.run_until(app, ctx, limit, search_is_settled);
    json!({"timed_out":!settled,"documents":app.state.search_state.closed.documents,
        "since_start_ns":started.elapsed().as_nanos(),
        "ui_thread_ns":frames.ui_ns,"longest_frame_ns":frames.longest_ns})
}

#[cfg(test)]
mod tests {
    use super::{RestoredTabs, run_bulk_close_profile};
    use crate::profile::fixtures::FileSet;
    use std::time::Duration;

    #[test]
    fn a_bulk_close_is_reported_with_every_tab_closed_stored_and_searched() {
        for (tabs, searching) in [
            (RestoredTabs::Untitled, true),
            (RestoredTabs::Files(FileSet::Distinct), false),
        ] {
            let limit = Duration::from_secs(20);
            let report = run_bulk_close_profile(5, tabs, searching, limit);
            assert_eq!(report["timed_out"], false, "{report}");
            assert_eq!(report["open_tabs"], 1, "{report}");
            assert_eq!(report["restored_tabs"], 1, "{report}");
            assert_eq!(report["reopenable_tabs"], 4, "{report}");
            assert!(report["commits"].as_u64().unwrap() >= 1, "{report}");
            if searching {
                let after = &report["search_after_the_close"];
                assert_eq!(after["documents"], 4, "{report}");
            }
        }
    }
}
