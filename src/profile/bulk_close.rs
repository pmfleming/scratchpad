//! Close Others in a large session, as the tab menu does it: the closed tabs
//! are committed to the store before they leave the strip, and every one of
//! them is a closed document afterwards.
use super::process_metrics::process_snapshot;
use super::session_restore::{RestoredTabs, drive_restore, restorable_tabs};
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

/// Restores a session of `count` tabs, loads all of them, closes all but the
/// first and searches the closed documents three times. After each step, and
/// after an idle time in which the store cleans up, reports what the store
/// remembers of the text handles it gave out and of the text it read for
/// searches, and the memory of the process.
#[must_use]
pub fn run_restored_handles_profile(count: usize, idle: Duration, limit: Duration) -> Value {
    let root = tempfile::tempdir().expect("restored handles root");
    let session = root.path().join("session");
    let saved = restorable_tabs(root.path(), count, RestoredTabs::Untitled);
    SessionStore::new(session)
        .persist(&saved, 0, 16.0, false)
        .expect("save the session to restore");
    drop(saved);
    let ctx = egui::Context::default();
    let mut app = ScratchpadApp::with_stores_and_runtime_startup(
        SessionStore::new(root.path().join("session")),
        SettingsStore::new(root.path().join("settings")),
        StartupOptions::default(),
    );
    app.set_session_persist_on_drop(false);
    crate::app::app_state::prepare_context_before_first_frame(&mut app, &ctx);
    let restored = drive_restore(&mut app, &ctx, Instant::now(), limit);
    let mut steps = vec![handles(&app, "restored")];
    let mut frames = Frames::default();
    close_other_slots(&mut app, 0);
    let mut finished =
        restored.loaded_ns.is_some() && frames.run_until(&mut app, &ctx, limit, nothing_is_closing);
    steps.push(handles(&app, "closed"));
    wait(&mut app, &ctx, idle);
    steps.push(handles(&app, "closed_idle"));
    app.open_search();
    app.set_search_scope(SearchScope::ClosedDocuments);
    for query in ["zanzibar", "zanzibars", "zanzibar"] {
        app.set_search_query(query);
        finished &= frames.run_until(&mut app, &ctx, limit, search_is_settled);
    }
    steps.push(handles(&app, "searched"));
    wait(&mut app, &ctx, idle);
    steps.push(handles(&app, "searched_idle"));
    json!({"tabs":count,"timed_out":!finished,"open_tabs":app.tab_manager.tabs.len(),"steps":steps})
}

/// Runs frames for `idle`.
fn wait(app: &mut ScratchpadApp, ctx: &egui::Context, idle: Duration) {
    Frames::default().run_until(app, ctx, idle, |_| false);
}

fn handles(app: &ScratchpadApp, step: &str) -> Value {
    let store = app.state.persistence.session_store.chunk_store_handle();
    let store = store.expect("an open store");
    let (entries, live, capacity) = store.restored_observation();
    json!({"step":step,"entries":entries,"live":live,"capacity":capacity,
        "scan_cache_bytes":store.scan_observation().0,
        "working_set_bytes":process_snapshot().working_set_bytes})
}

#[cfg(test)]
mod tests {
    use super::{RestoredTabs, run_bulk_close_profile, run_restored_handles_profile};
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

    #[test]
    fn the_restored_handles_are_reported_after_every_step() {
        let limit = Duration::from_secs(20);
        let report = run_restored_handles_profile(5, Duration::from_millis(1), limit);
        assert_eq!(report["timed_out"], false, "{report}");
        assert_eq!(report["open_tabs"], 1, "{report}");
        let steps = report["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 5, "{report}");
        assert!(steps[0]["live"].as_u64().unwrap() >= 5, "{report}");
    }
}
