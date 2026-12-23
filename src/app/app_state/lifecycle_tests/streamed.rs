//! Saved sessions that stream in, are loaded and are saved again, with what
//! can happen to their tabs and files in between.
use super::restore::{deliver, hold_restore};
use super::{BufferState, ScratchpadApp, SessionStore, WorkspaceTab, test_app};
use crate::app::app_state::PendingBackgroundAction;
use crate::app::app_state::test_support::{disk_buffer, split_tab, write_file};
use crate::app::commands::{AppCommand, WorkspaceCommand, handle_command};
use crate::app::path_identity::probe_counts;
use crate::app::services::background_io::BackgroundIoResult;
use crate::app::services::session_manager;
use crate::app::services::session_store::{ColdSessionTab, SessionActiveSurface};
use std::fs::{hard_link, remove_file};
use std::path::Path;

fn note(name: &str) -> BufferState {
    BufferState::new(name.to_owned(), format!("text of {name}"), None)
}

/// The document of the file `name`, which is written with the same text.
fn file(root: &Path, name: &str) -> BufferState {
    let text = format!("text of {name}");
    disk_buffer(&write_file(root, name, &text), &text)
}

fn tabs_of(buffers: impl IntoIterator<Item = BufferState>) -> Vec<WorkspaceTab> {
    buffers.into_iter().map(WorkspaceTab::new).collect()
}

/// An app that waits for a saved session, whose results a test delivers.
struct Restoring {
    app: ScratchpadApp,
    store: SessionStore,
    request_id: u64,
    active: usize,
    shells: std::vec::IntoIter<(usize, WorkspaceTab, Option<ColdSessionTab>)>,
}

impl Restoring {
    /// Saves `tabs` with the tab at `active` active and starts restoring them.
    fn start(root: &Path, tabs: &[WorkspaceTab], active: usize) -> Self {
        let mut app = test_app(root);
        let store = app.state.persistence.session_store.clone();
        store.persist(tabs, active, 16.0, false).unwrap();
        let request_id = hold_restore(&mut app);
        let mut shells = Vec::new();
        let on_tab = |index, tab, unloaded| {
            shells.push((index, tab, unloaded));
            true
        };
        store.load_streaming(|_, _| true, on_tab).unwrap();
        Self {
            app,
            store,
            request_id,
            active,
            shells: shells.into_iter(),
        }
    }

    /// Delivers the next `count` tabs, the active one first.
    fn stream(&mut self, count: usize) {
        for (tab_index, tab, cold_session_tab) in self.shells.by_ref().take(count) {
            let result = BackgroundIoResult::SessionTabRestored {
                request_id: self.request_id,
                tab_index,
                cold_session_tab,
                tab: Box::new(tab),
            };
            deliver(&mut self.app, result);
        }
    }

    /// Delivers the remaining tabs and the end of the restore, but does not
    /// let the tabs load.
    fn finish(mut self) -> (ScratchpadApp, SessionStore) {
        self.stream(usize::MAX);
        let restored = crate::app::services::session_store::RestoredSession {
            tabs: Vec::new(),
            active_tab_index: self.active,
            active_surface: SessionActiveSurface::Workspace,
            restore_status: None,
        };
        let result = BackgroundIoResult::SessionRestored {
            request_id: self.request_id,
            result: Ok(Some(restored)),
        };
        deliver(&mut self.app, result);
        assert!(!self.app.startup_restore_pending());
        (self.app, self.store)
    }
}

/// Each tab's documents: name, file name and text, the text loaded if needed.
fn loaded(app: &mut ScratchpadApp) -> Vec<Vec<(String, Option<String>, String)>> {
    for index in 0..app.tab_manager.tabs.len() {
        app.hydrate_tab_if_needed(index);
    }
    contents(&app.tab_manager.tabs)
}

fn contents(tabs: &[WorkspaceTab]) -> Vec<Vec<(String, Option<String>, String)>> {
    let document = |buffer: &BufferState| {
        let path = buffer.path.as_ref();
        let file = path.map(|path| path.file_name().unwrap().to_string_lossy().into_owned());
        (buffer.name.clone(), file, buffer.text())
    };
    tabs.iter()
        .map(|tab| {
            let mut documents: Vec<_> = tab.buffers().map(document).collect();
            documents.sort();
            documents
        })
        .collect()
}

/// The indexes and the duplicated names are what making them again would
/// give, and no content is kept for a tab that has another document.
fn assert_consistent(app: &ScratchpadApp) {
    let manager = &app.tab_manager;
    // Checked against the tabs in debug builds, like every frame's.
    let _ = app.state.chrome.duplicate_names.of(manager);
    let mut rebuilt = manager.clone();
    rebuilt.rebuild_buffer_tab_index();
    assert_eq!(manager.buffer_tab_index, rebuilt.buffer_tab_index);
    assert_eq!(manager.path_tab_index, rebuilt.path_tab_index);
    for (&index, unloaded) in manager.cold_session_tabs() {
        let shell = manager.tabs[index].buffers();
        let mut shell: Vec<_> = shell.map(|b| (b.id, b.path.clone())).collect();
        let stored = unloaded.buffers.iter();
        let mut stored: Vec<_> = stored.map(|b| (b.id, b.path.clone())).collect();
        shell.sort();
        stored.sort();
        assert_eq!(shell, stored, "tab {index}");
    }
}

fn names(app: &ScratchpadApp) -> Vec<String> {
    let tabs = app.tab_manager.tabs.iter();
    tabs.map(|tab| tab.active_buffer().name.clone()).collect()
}

/// Saves the app's session and reads it as the next start would.
fn saved_again(app: &mut ScratchpadApp, store: &SessionStore) -> Vec<WorkspaceTab> {
    app.tab_manager.mark_session_dirty();
    session_manager::persist_session_now(app).unwrap();
    store.load().unwrap().unwrap().tabs
}

/// Opens the file of a saved tab by hand, before that tab streams in.
fn open_by_hand(app: &mut ScratchpadApp, path: &Path) {
    let text = std::fs::read_to_string(path).unwrap();
    let end = app.tab_manager.tabs.len();
    let tab = WorkspaceTab::new(disk_buffer(path, &text));
    app.tab_manager.insert_tab(end, tab);
}

/// A saved tab whose file was opened by hand meanwhile is not added. That used
/// to leave the others in the order they streamed in, with the focus on
/// whatever tab had the saved position.
#[test]
fn a_rejected_tab_leaves_the_saved_order_and_focus() {
    let root = tempfile::tempdir().unwrap();
    let mut tabs = tabs_of([note("a"), file(root.path(), "twice"), note("b"), note("c")]);
    let (split, _) = split_tab(note("d"), file(root.path(), "e"));
    tabs.push(split);
    let mut restoring = Restoring::start(root.path(), &tabs, 3);
    restoring.stream(2);
    open_by_hand(&mut restoring.app, &root.path().join("twice"));
    restoring.stream(2);
    assert_eq!(restoring.app.tab_manager.tabs.len(), 4);
    assert_consistent(&restoring.app);
    let (mut app, store) = restoring.finish();
    assert_consistent(&app);
    assert_eq!(app.tab_manager.active_tab_index, 2);
    let mut expected = contents(&tabs);
    let twice = expected.remove(1);
    expected.push(twice);
    assert_eq!(loaded(&mut app), expected);
    assert_eq!(contents(&saved_again(&mut app, &store)), expected);
}

/// A split that shares one of its files with an open tab keeps the other, and
/// loading or saving it does not bring the shared one back.
#[test]
fn a_split_with_an_open_file_keeps_only_its_other_document() {
    let root = tempfile::tempdir().unwrap();
    let (split, _) = split_tab(file(root.path(), "shared"), note("kept"));
    let mut tabs = tabs_of([note("first"), note("last")]);
    tabs.insert(1, split);
    let mut expected = contents(&tabs);
    let shared = expected[1].remove(1);
    assert_eq!(shared.0, "shared");
    expected.push(vec![shared]);
    let mut restoring = Restoring::start(root.path(), &tabs, 0);
    restoring.stream(1);
    open_by_hand(&mut restoring.app, &root.path().join("shared"));
    let (mut app, store) = restoring.finish();
    assert_consistent(&app);
    // Saved while the split is unloaded, and after loading it.
    assert_eq!(contents(&saved_again(&mut app, &store)), expected);
    assert_eq!(loaded(&mut app), expected);
    assert_eq!(contents(&saved_again(&mut app, &store)), expected);
}

/// The second name of an open file is detached from its shell and from the
/// content behind the shell, so loading it needs no more care than another
/// tab, and its text is kept through a restart.
#[test]
fn an_alias_in_a_saved_session_is_one_recovered_copy_from_then_on() {
    let root = tempfile::tempdir().unwrap();
    let a = file(root.path(), "a");
    let link = root.path().join("link");
    hard_link(a.path.as_ref().unwrap(), &link).unwrap();
    let mut alias = disk_buffer(&link, "edited under the other name");
    alias.is_dirty = true;
    let tabs = tabs_of([note("first"), a, alias, note("last")]);
    let (mut app, store) = Restoring::start(root.path(), &tabs, 0).finish();
    assert_consistent(&app);
    let recovered = app.tab_manager.tabs[2].active_buffer();
    assert!(recovered.path.is_none() && recovered.is_dirty);
    let restarted = contents(&saved_again(&mut app, &store));
    let _ = probe_counts::take();
    assert!(app.hydrate_tab_if_needed(2));
    assert_eq!(probe_counts::take().filesystem(), 0);
    let expected = loaded(&mut app);
    assert_eq!(expected[1][0].1.as_deref(), Some("a"));
    assert_eq!(expected[2][0].1, None);
    assert_eq!(expected[2][0].2, "edited under the other name");
    assert_eq!(restarted, expected);
    assert_eq!(contents(&saved_again(&mut app, &store)), expected);
}

/// The names of files can change while a restore streams in. The end of it
/// looks at them again. So does the end of one that failed, when the tabs that
/// came through stay beside files the app was started with.
#[test]
fn a_file_that_gets_a_second_name_during_the_restore_has_one_owner_after_it() {
    for fails in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let tabs = tabs_of(["a", "b", "c"].map(|name| file(root.path(), name)));
        let mut restoring = Restoring::start(root.path(), &tabs, 2);
        restoring.stream(3);
        let [a, b] = ["a", "b"].map(|name| root.path().join(name));
        remove_file(&b).unwrap();
        hard_link(&a, &b).unwrap();
        let app = if fails {
            let actions = &mut restoring.app.state.background_io;
            let pending = actions.pending_background_action_mut(restoring.request_id);
            if let Some(PendingBackgroundAction::StartupRestore(action)) = pending {
                action.startup_options.files = vec![root.path().join("c")];
            }
            let result = BackgroundIoResult::SessionRestored {
                request_id: restoring.request_id,
                result: Err("injected failure".into()),
            };
            deliver(&mut restoring.app, result);
            restoring.app
        } else {
            restoring.finish().0
        };
        let tabs = &app.tab_manager.tabs;
        let has_file: Vec<_> = tabs
            .iter()
            .map(|tab| tab.active_buffer().path.is_some())
            .collect();
        assert_eq!(has_file, [true, false, true], "fails: {fails}");
        assert_eq!(app.tab_manager.active_tab_index, 2);
        assert_consistent(&app);
    }
}

/// Tabs opened, closed and combined while others stream in: the saved ones
/// end in their order, each with its own content, and the new ones after them.
#[test]
fn tabs_moved_during_the_restore_do_not_disturb_the_saved_order() {
    let root = tempfile::tempdir().unwrap();
    let mut tabs = tabs_of(["a", "b", "c", "d", "e"].map(note));
    tabs.push(WorkspaceTab::new(file(root.path(), "f")));
    let expected = contents(&tabs);
    let mut restoring = Restoring::start(root.path(), &tabs, 3);
    restoring.stream(3);
    let app = &mut restoring.app;
    assert_eq!(names(app)[..2], ["d", "e"]);
    let new = WorkspaceTab::new(file(root.path(), "new"));
    app.tab_manager.insert_tab(0, new);
    restoring.stream(2);
    let app = &mut restoring.app;
    assert_consistent(app);
    let at = |app: &ScratchpadApp, name: &str| {
        let position = names(app).iter().position(|open| open == name);
        position.unwrap()
    };
    let (source_index, target_index) = (at(app, "b"), at(app, "a"));
    let combine = WorkspaceCommand::CombineTabIntoTab {
        source_index,
        target_index,
    };
    handle_command(app, AppCommand::Workspace(combine));
    let closed = at(app, "e");
    app.tab_manager.close_tab_internal(closed);
    assert_consistent(app);
    let (mut app, store) = restoring.finish();
    assert_consistent(&app);
    let mut combined = [expected[0].clone(), expected[1].clone()].concat();
    combined.sort();
    let new = vec![("new".into(), Some("new".into()), "text of new".into())];
    let expected = [
        combined,
        expected[2].clone(),
        expected[3].clone(),
        expected[5].clone(),
        new,
    ];
    assert_eq!(app.tab_manager.active_tab_index, 2);
    assert_eq!(loaded(&mut app), expected);
    assert_eq!(contents(&saved_again(&mut app, &store)), expected);
}

/// Loading a tab says nothing about the files of others: a changed document
/// whose file has gone keeps its path until something looks at that file, and
/// becomes a recovered copy when it is loaded itself. Before, loading any tab
/// detached every such document.
#[test]
fn loading_a_tab_does_not_detach_the_missing_file_of_another() {
    use crate::app::domain::BufferFreshness;
    let root = tempfile::tempdir().unwrap();
    let mut missing = file(root.path(), "missing");
    missing.is_dirty = true;
    let path = missing.path.clone().unwrap();
    let tabs = tabs_of([note("active"), note("loaded"), missing]);
    let (mut app, _) = Restoring::start(root.path(), &tabs, 0).finish();
    let mut open = file(root.path(), "open");
    (open.is_dirty, open.freshness) = (true, BufferFreshness::MissingOnDisk);
    let open_path = open.path.clone();
    app.tab_manager.insert_tab(3, WorkspaceTab::new(open));
    remove_file(&path).unwrap();
    assert!(app.hydrate_tab_if_needed(1));
    let path_of = |app: &ScratchpadApp, tab: usize| {
        let buffer = app.tab_manager.tabs[tab].active_buffer();
        buffer.path.clone()
    };
    assert_eq!(path_of(&app, 2).as_ref(), Some(&path));
    assert_eq!(path_of(&app, 3), open_path);
    assert!(app.hydrate_tab_if_needed(2));
    assert_eq!(path_of(&app, 2), None);
    let recovered = app.tab_manager.tabs[2].active_buffer();
    assert_eq!(recovered.text(), "text of missing");
    assert!(app.tab_manager.find_tab_by_path(&path).is_none());
    assert_consistent(&app);
}

/// A loaded tab takes the place of its shell without a look at the disk, so a
/// second name given to one of its files since the restore is not noticed by
/// loading it, as it is not for a tab that was open all along. Before, loading
/// any tab compared all files again.
#[test]
fn loading_a_tab_does_not_look_at_the_names_of_its_file_again() {
    let root = tempfile::tempdir().unwrap();
    let tabs = tabs_of(["a", "b", "c"].map(|name| file(root.path(), name)));
    let (mut app, _) = Restoring::start(root.path(), &tabs, 2).finish();
    let [a, b] = ["a", "b"].map(|name| root.path().join(name));
    remove_file(&b).unwrap();
    hard_link(&a, &b).unwrap();
    assert!(app.hydrate_tab_if_needed(0));
    assert!(app.hydrate_tab_if_needed(1));
    let paths = app.tab_manager.tabs.iter();
    let paths: Vec<_> = paths
        .map(|tab| tab.active_buffer().path.is_some())
        .collect();
    assert_eq!(paths, [true, true, true]);
    assert_consistent(&app);
    // Neither name opens a third tab.
    for name in [&a, &b] {
        assert!(app.tab_manager.find_tab_by_path(name).is_some());
    }
    // The next look at all files gives the file one owner again.
    let tabs = std::mem::take(&mut app.tab_manager.tabs);
    app.tab_manager.set_tabs(tabs, 2);
    let paths = app.tab_manager.tabs.iter();
    let paths: Vec<_> = paths
        .map(|tab| tab.active_buffer().path.is_some())
        .collect();
    assert_eq!(paths, [true, false, true]);
}
