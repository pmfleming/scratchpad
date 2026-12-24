use super::TABS_VISITED;
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::{
    self, disk_buffer, note, split_tab, test_app, wait_for_background_io, write_file,
};
use crate::app::app_state::workspace::lifecycle;
use crate::app::domain::{CharCursor, CursorRange, WorkspaceTab};
use crate::app::services::session_manager::{
    maybe_persist_session, persist_session_now, request_session_persist,
};
use crate::app::services::session_store::SessionStore;
use std::path::Path;

#[test]
fn close_during_a_writer_pause_keeps_a_newer_edit_and_a_later_close_commits_it() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_support::test_app(root.path());
    app.tab_manager.set_tabs(
        vec![WorkspaceTab::new(crate::app::domain::BufferState::new(
            "close".into(),
            "accepted".into(),
            None,
        ))],
        0,
    );
    crate::app::services::session_manager::persist_session_now(&mut app).unwrap();
    let store = app.state.persistence.session_store.clone();
    let pause = store
        .profile_pause_writer(std::time::Duration::from_millis(200))
        .unwrap();
    lifecycle::perform_close_tab(&mut app, 0);
    assert_eq!(app.tab_manager.tabs.len(), 1);
    app.tab_manager
        .active_tab_mut()
        .unwrap()
        .active_buffer_mut()
        .replace_text("newer accepted text".into());
    test_support::wait_for_background_io(&mut app);
    pause.join().unwrap().unwrap();
    assert_eq!(app.tab_manager.tabs.len(), 1);
    assert_eq!(
        app.tab_manager.active_tab().unwrap().active_buffer().text(),
        "newer accepted text"
    );
    lifecycle::perform_close_tab(&mut app, 0);
    test_support::wait_for_background_io(&mut app);
    assert!(
        app.tab_manager.tabs.is_empty(),
        "{:?}",
        app.state.status.current
    );
    assert_eq!(store.newest_closed_text(), "newer accepted text");
}

fn app_with(root: &Path, tabs: Vec<WorkspaceTab>) -> ScratchpadApp {
    let mut app = test_app(root);
    app.tab_manager.set_tabs(tabs, 0);
    persist_session_now(&mut app).unwrap();
    app
}

/// One note a name, holding "text of" its name.
fn notes(names: &[&str]) -> Vec<WorkspaceTab> {
    let note = |name: &&str| WorkspaceTab::new(note(name, &format!("text of {name}")));
    names.iter().map(note).collect()
}

fn open(app: &ScratchpadApp) -> Vec<&str> {
    let tabs = app.tab_manager.tabs.iter();
    tabs.flat_map(|tab| tab.buffers().map(|buffer| buffer.name.as_str()))
        .collect()
}

/// The closed documents of the store, the first one closed first.
fn closed(store: &SessionStore) -> Vec<String> {
    let closed = store.closed_tabs().unwrap();
    let texts = closed.iter().rev().map(|closed| {
        let tab = store.restore_closed_tab(&closed.token).unwrap();
        let text = tab.active_buffer().text();
        text.strip_prefix("text of ").unwrap().to_owned()
    });
    texts.collect()
}

fn edit(app: &mut ScratchpadApp, index: usize) {
    let tab = &mut app.tab_manager.tabs.as_mut_slice()[index];
    let caret = CursorRange::one(CharCursor::new(0));
    let text = [(0..0, "text of ".to_owned())];
    let buffer = tab.active_buffer_mut();
    buffer
        .replace_char_ranges_with_undo(&text, caret, caret)
        .unwrap();
}

fn store(app: &ScratchpadApp) -> SessionStore {
    app.state.persistence.session_store.clone()
}

/// The work of a bulk close grows with the tabs, not with their square: one
/// commit, and one look at each tab before it and after it.
#[test]
fn many_tabs_close_with_one_commit_in_the_order_given() {
    let root = tempfile::tempdir().unwrap();
    let paths: Vec<_> = (0..60)
        .map(|n| {
            write_file(
                root.path(),
                &format!("{n:02}.txt"),
                &format!("text of {n:02}"),
            )
        })
        .collect();
    let files = paths.iter().enumerate();
    let files = files.map(|(n, path)| disk_buffer(path, &format!("text of {n:02}")));
    let mut app = app_with(root.path(), files.map(WorkspaceTab::new).collect());
    let store = store(&app);
    let commits = store.commit_epoch();
    let _ = TABS_VISITED.take();
    lifecycle::perform_close_tabs(&mut app, (0..60).rev().filter(|n| *n != 7).collect());
    assert_eq!(app.tab_manager.tabs.len(), 60, "they wait for the commit");
    wait_for_background_io(&mut app);
    assert_eq!(open(&app), ["07.txt"]);
    assert_eq!(store.commit_epoch() - commits, 1);
    assert_eq!(TABS_VISITED.take(), 120);
    let expected = (0..60).rev().filter(|n| *n != 7).map(|n| format!("{n:02}"));
    assert_eq!(closed(&store), expected.collect::<Vec<_>>());
    let recent: Vec<_> = app.state.recently_closed_files.iter().collect();
    let recent: Vec<_> = recent.iter().map(|recent| recent.path.clone()).collect();
    let last_first = (0..11).filter(|n| *n != 7).map(|n| paths[n].clone());
    assert_eq!(recent, last_first.collect::<Vec<_>>());

    drop(app);
    let restored = store.load().unwrap().unwrap();
    assert_eq!(restored.tabs.len(), 1);
    assert_eq!(restored.tabs[0].active_buffer().text(), "text of 07");
}

#[test]
fn a_tab_edited_while_its_batch_is_committed_stays_open_with_the_edit() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with(root.path(), notes(&["a", "b", "c", "d"]));
    let store = store(&app);
    let release = store.hold_writer_for_test();
    lifecycle::perform_close_tabs(&mut app, vec![3, 2, 1]);
    edit(&mut app, 2);
    drop(release);
    wait_for_background_io(&mut app);
    assert_eq!(open(&app), ["a", "c"]);
    assert_eq!(
        app.tab_manager.tabs[1].active_buffer().text(),
        "text of text of c"
    );
    persist_session_now(&mut app).unwrap();
    assert_eq!(closed(&store), ["d", "b"], "it is open, so not closed");
    let restored = store.load().unwrap().unwrap();
    assert_eq!(restored.tabs[1].active_buffer().text(), "text of text of c");
}

/// One edited before its commit starts is left out of it.
#[test]
fn a_tab_edited_while_its_batch_waits_stays_open() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with(root.path(), notes(&["a", "b", "c"]));
    let store = store(&app);
    let release = store.hold_writer_for_test();
    edit(&mut app, 0);
    request_session_persist(&mut app);
    lifecycle::perform_close_tabs(&mut app, vec![2, 1]);
    assert!(!app.state.persistence.close_in_flight, "a save runs first");
    edit(&mut app, 1);
    drop(release);
    wait_for_background_io(&mut app);
    assert_eq!(open(&app), ["a", "b"]);
    assert_eq!(closed(&store), ["c"]);
}

#[test]
fn a_failed_commit_keeps_the_whole_batch_open_until_it_is_closed_again() {
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with(root.path(), notes(&["a", "b", "c", "d"]));
    let store = store(&app);
    // Only one of the three is refused.
    store.exec_for_test("CREATE TRIGGER refuse BEFORE INSERT ON closed_tabs WHEN (SELECT count(*) FROM closed_tabs)=1 BEGIN SELECT RAISE(ABORT, 'no room'); END;");
    let commits = store.commit_epoch();
    lifecycle::perform_close_tabs(&mut app, vec![3, 2, 1]);
    wait_for_background_io(&mut app);
    assert_eq!(open(&app), ["a", "b", "c", "d"]);
    assert!(closed(&store).is_empty());
    assert_eq!(store.commit_epoch(), commits);
    assert!(app.state.recently_closed_files.is_empty());
    assert!(app.tab_manager.session_dirty);
    let persistence = &app.state.persistence;
    assert!(persistence.close_queue.is_empty() && !persistence.close_in_flight);
    assert!(persistence.save_failed_at.is_some(), "the timed save waits");
    let failures = app.state.status.history.len();
    maybe_persist_session(&mut app, &eframe::egui::Context::default());
    wait_for_background_io(&mut app);
    assert_eq!(app.state.status.history.len(), failures, "told once");

    store.exec_for_test("DROP TRIGGER refuse");
    lifecycle::perform_close_tabs(&mut app, vec![3, 2, 1]);
    wait_for_background_io(&mut app);
    assert_eq!(open(&app), ["a"]);
    assert_eq!(closed(&store), ["d", "c", "b"]);
    assert_eq!(app.state.persistence.save_failed_at, None);
}

/// Its tabs must not be stuck, and what is still queued is not sent to it.
#[test]
fn a_store_that_takes_nothing_more_is_not_asked_and_the_tabs_close() {
    let root = tempfile::tempdir().unwrap();
    let (split, view) = split_tab(note("left", "text of left"), note("right", "text of right"));
    let mut tabs = vec![split];
    tabs.extend(notes(&["b", "c", "d"]));
    let mut app = app_with(root.path(), tabs);
    let store = store(&app);
    let release = store.hold_writer_for_test();
    lifecycle::perform_close_tabs(&mut app, vec![3, 2]);
    crate::app::commands::perform_close_view(&mut app, view);
    lifecycle::perform_close_tabs(&mut app, vec![1]);
    let blocking = store.clone();
    let blocked = std::thread::spawn(move || blocking.block_writes_for_test());
    drop(release);
    blocked.join().unwrap();
    // The first commit may still have come before the store was blocked.
    wait_for_background_io(&mut app);
    assert_eq!(open(&app), ["left"]);
    let kept = app.state.persistence.pending_closed_tabs.len();
    assert!(kept == 2 || kept == 4, "{kept} kept in memory");
    let next = app.state.background_io.next_request_id;
    lifecycle::perform_close_tabs(&mut app, vec![0]);
    assert!(app.tab_manager.tabs.is_empty());
    assert_eq!(app.state.background_io.next_request_id, next, "not asked");
}

#[test]
fn a_view_in_the_queue_is_committed_between_the_tabs_around_it() {
    let root = tempfile::tempdir().unwrap();
    let (split, view) = split_tab(note("left", "text of left"), note("right", "text of right"));
    let mut tabs = vec![split];
    tabs.extend(notes(&["b", "c", "d", "e"]));
    let mut app = app_with(root.path(), tabs);
    let store = store(&app);
    let release = store.hold_writer_for_test();
    edit(&mut app, 4);
    request_session_persist(&mut app);
    lifecycle::perform_close_tabs(&mut app, vec![3, 2]);
    crate::app::commands::perform_close_view(&mut app, view);
    // Asked twice, closed once.
    lifecycle::perform_close_tabs(&mut app, vec![1, 2]);
    let commits = store.commit_epoch();
    drop(release);
    wait_for_background_io(&mut app);
    assert_eq!(open(&app), ["left", "e"]);
    assert_eq!(
        store.commit_epoch() - commits,
        4,
        "a save, tabs, a view, a tab"
    );
    assert_eq!(closed(&store), ["d", "c", "right", "b"]);
    assert_eq!(app.tab_manager.tabs[0].layout.leaf_count(), 1);
}

#[test]
fn close_all_archives_the_notes_forgets_blank_ones_and_keeps_input_on_its_way() {
    let root = tempfile::tempdir().unwrap();
    let mut tabs = notes(&["a", "b", "c"]);
    tabs.insert(1, WorkspaceTab::untitled());
    tabs.push(WorkspaceTab::untitled());
    let mut app = app_with(root.path(), tabs);
    let store = store(&app);
    app.tab_manager.tabs[3].layout.views_mut()[0]
        .deferred_editor_events
        .push(eframe::egui::Event::Text("kept".into()));
    let commits = store.commit_epoch();
    lifecycle::perform_close_tabs(&mut app, vec![4, 3, 2, 1, 0]);
    let status = app.state.status.current.as_ref().unwrap();
    assert!(format!("{status:?}").contains("Still applying your input"));
    wait_for_background_io(&mut app);
    assert_eq!(open(&app), ["c"]);
    assert_eq!(store.commit_epoch() - commits, 1);
    assert_eq!(closed(&store), ["b", "a"]);
    assert_eq!(store.integer_for_test("SELECT count(*) FROM documents"), 3);

    app.tab_manager.tabs[0].layout.views_mut()[0]
        .deferred_editor_events
        .clear();
    lifecycle::perform_close_tabs(&mut app, vec![0]);
    wait_for_background_io(&mut app);
    assert!(app.tab_manager.tabs.is_empty());
    assert_eq!(closed(&store), ["b", "a", "c"]);
}

/// Tabs of a restored session whose text is still in the store only, before,
/// between and after kept ones, while the tabs are being loaded one by one.
#[test]
fn unloaded_tabs_close_and_stay_with_their_own_text() {
    let names = ["a", "b", "c", "d", "e", "f", "g"];
    let root = tempfile::tempdir().unwrap();
    let mut app = app_with(root.path(), notes(&names));
    let store = store(&app);
    for index in 1..7 {
        let (shell, unloaded) = SessionStore::unloaded_for_test(&app.tab_manager.tabs[index]);
        app.tab_manager.tabs[index] = shell;
        app.tab_manager.set_cold_session_tab(index, unloaded);
    }
    app.tab_manager.rebuild_buffer_tab_index();
    app.queue_next_progressive_session_hydration();
    let release = store.hold_writer_for_test();
    lifecycle::perform_close_tabs(&mut app, vec![5, 4, 1]);
    assert_eq!(app.tab_manager.cold_session_tabs().len(), 6);
    drop(release);
    wait_for_background_io(&mut app);
    assert_eq!(open(&app), ["a", "c", "d", "g"], "loading changes no tab");
    assert!(app.tab_manager.cold_session_tabs().is_empty(), "it went on");
    let texts = app.tab_manager.tabs.iter();
    let texts: Vec<_> = texts.map(|tab| tab.active_buffer().text()).collect();
    assert_eq!(texts, ["text of a", "text of c", "text of d", "text of g"]);
    assert_eq!(closed(&store), ["f", "e", "b"]);
    persist_session_now(&mut app).unwrap();
    assert_eq!(store.load().unwrap().unwrap().tabs.len(), 4);
}
