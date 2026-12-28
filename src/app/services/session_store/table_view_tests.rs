//! How a document's Markdown tables are shown, through the session and every
//! path that opens the document again. Which table of a changed file is which
//! is tested in `domain::markdown::table_views::placing`.
use super::{Restorer, cold_tab_from_workspace_tab};
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::{
    self, add_tab, close_tab, disk_buffer, test_app, wait_for_background_io, write_file,
};
use crate::app::domain::markdown::FenceIndexStatus;
use crate::app::domain::{BufferId, BufferState, WorkspaceTab};
use crate::app::services::file_controller::FileController;
use crate::app::services::session_manager;
use std::path::Path;
use std::time::{Duration, Instant};

const TABLE: &str = "| Name | Notes |\n|---|---|\n| one | first |\n";

/// Its table's header is on line 2.
fn text() -> String {
    format!("# Things\n\n{TABLE}\nEnd.\n")
}

fn metrics_guard() -> crate::app::capacity_metrics::MetricsTestGuard {
    crate::app::capacity_metrics::markdown_work_guard()
}

/// Reads the active document's fences to the end, as drawing it does.
fn scan(app: &mut ScratchpadApp) -> BufferId {
    let id = test_support::buffer(app).id;
    app.ensure_markdown_fence_index(id);
    app.sync_markdown_fence_edits(id);
    let started = Instant::now();
    let complete = |app: &ScratchpadApp| {
        let index = app.markdown_fence_index(id);
        index.map(|index| index.status()) == Some(FenceIndexStatus::Complete)
    };
    while !complete(app) {
        assert!(started.elapsed().as_secs() < 30, "the scan ends");
        app.maintain_markdown_fence_indexes();
        app.drain_background_io_results();
        std::thread::sleep(Duration::from_millis(1));
    }
    id
}

/// Wraps the table on `line` and makes its second column a fifth of the pane wide.
fn show(app: &mut ScratchpadApp, line: usize) {
    let id = scan(app);
    let fences = &mut app.state.background_io.markdown_fences;
    let views = fences.get_mut(id).unwrap().views_mut();
    views.set_wrap(line, true);
    views.set_widths(line, 2, [(1, Some(0.2))]);
}

/// Whether the active document's table on `line` is shown as [`show`] says.
fn is_shown(app: &mut ScratchpadApp, line: usize) -> bool {
    let id = scan(app);
    let fences = &mut app.state.background_io.markdown_fences;
    let view = fences.get_mut(id).unwrap().views().get(line);
    view.is_some_and(|view| view.wrap() == Some(true) && view.widths(2) == [None, Some(0.2)])
}

fn markdown_tab(mut buffer: BufferState) -> WorkspaceTab {
    buffer.markdown = true;
    WorkspaceTab::new(buffer)
}

/// An app showing `file.md` of `root` with its table as [`show`] says.
fn app_with_file(root: &Path) -> ScratchpadApp {
    let path = write_file(root, "file.md", &text());
    let mut app = test_app(root);
    let tab = markdown_tab(disk_buffer(&path, &text()));
    app.tab_manager.set_tabs(vec![tab], 0);
    show(&mut app, 2);
    app
}

#[test]
fn the_session_keeps_how_tables_are_shown() {
    let _metrics = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with_file(root.path());
    session_manager::persist_session_now(&mut app).unwrap();
    assert!(
        !test_support::buffer(&app).is_dirty,
        "the file is as it was"
    );
    let store = app.state.persistence.session_store.clone();
    let restored = store.load().unwrap().unwrap().tabs;
    // A tab that is not loaded yet holds it too, and gives it back.
    let cold = cold_tab_from_workspace_tab(&restored[0]);
    let shell = Restorer::cold_tab_shell(&cold);
    let saved = |tab: &WorkspaceTab| tab.active_buffer().tables.clone();
    assert!(saved(&restored[0]).is_some());
    assert_eq!(saved(&shell), saved(&restored[0]));
    let again = cold_tab_from_workspace_tab(&shell);
    assert_eq!(again.buffers[0].tables, saved(&shell));

    // Saved before it is ever drawn, nothing is lost.
    app.tab_manager.set_tabs(restored, 0);
    app.maintain_markdown_fence_indexes();
    session_manager::persist_session_now(&mut app).unwrap();
    let restored = store.load().unwrap().unwrap().tabs;
    app.tab_manager.set_tabs(restored, 0);
    assert!(is_shown(&mut app, 2));

    // Reset, it is as it comes the next time too.
    let id = test_support::buffer(&app).id;
    let fences = &mut app.state.background_io.markdown_fences;
    fences.get_mut(id).unwrap().views_mut().put(2, None);
    session_manager::persist_session_now(&mut app).unwrap();
    let restored = store.load().unwrap().unwrap().tabs;
    assert_eq!(saved(&restored[0]), None);
}

/// Closed and opened again, by the archive or as a file, with the text it had
/// or changed meanwhile.
#[test]
fn a_file_opened_again_shows_its_tables_as_before() {
    let _metrics = metrics_guard();
    for changed in [false, true] {
        for as_file in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let mut app = app_with_file(root.path());
            add_tab(&mut app, BufferState::new("other".into(), "x".into(), None));
            close_tab(&mut app, 0);
            let path = root.path().join("file.md");
            let mut line = 2;
            if changed {
                let more = "| a | b |\n|---|---|\n\n".repeat(20);
                std::fs::write(&path, format!("{more}{}", text())).unwrap();
                line += 60;
            }
            if as_file {
                FileController::open_external_paths(&mut app, vec![path]);
            } else {
                let store = &app.state.persistence.session_store;
                let archive = store.closed_tabs().unwrap().remove(0);
                let tab = store.reopen_archive(&archive.token).unwrap();
                app.tab_manager.set_tabs(vec![tab], 0);
            }
            wait_for_background_io(&mut app);
            let case = format!("changed {changed}, as a file {as_file}");
            assert!(test_support::buffer(&app).markdown, "{case}");
            assert!(is_shown(&mut app, line), "{case}");
        }
    }
}

/// The file changes on disk while it is open, and is loaded again.
#[test]
fn a_reloaded_file_shows_its_tables_as_before() {
    let _metrics = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with_file(root.path());
    session_manager::persist_session_now(&mut app).unwrap();
    let path = root.path().join("file.md");
    std::fs::write(&path, format!("{}{}", "New.\n\n".repeat(50), text())).unwrap();
    FileController::reload_buffer_from_disk(&mut app, 0);
    wait_for_background_io(&mut app);
    assert!(test_support::buffer(&app).text().starts_with("New."));
    assert!(is_shown(&mut app, 102));
}
