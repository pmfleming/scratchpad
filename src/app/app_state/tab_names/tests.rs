use super::duplicate_name_counts;
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::{
    buffer_mut, close_tab, close_view, disk_buffer, note, split_tab, test_app,
    wait_for_background_io, write_file,
};
use crate::app::commands::{AppCommand, WorkspaceCommand, handle_command};
use crate::app::domain::{BufferState, WorkspaceTab};
use crate::app::services::file_controller::FileController;

/// A case: its label, the tab names, and the duplicated names with their counts.
type Case = (
    &'static str,
    &'static [&'static str],
    &'static [(&'static str, usize)],
);

#[test]
fn only_names_more_than_one_tab_has_are_counted() {
    let cases: [Case; 4] = [
        ("no tabs", &[], &[]),
        ("all different", &["a.txt", "b.txt"], &[]),
        (
            "one name twice",
            &["a.txt", "b.txt", "a.txt"],
            &[("a.txt", 2)],
        ),
        (
            "two names repeated",
            &["c.md", "a.txt", "c.md", "a.txt", "c.md"],
            &[("a.txt", 2), ("c.md", 3)],
        ),
    ];
    for (case, names, expected) in cases {
        let tabs: Vec<_> = names
            .iter()
            .map(|name| {
                WorkspaceTab::new(BufferState::new((*name).to_owned(), String::new(), None))
            })
            .collect();
        let mut counts: Vec<_> = duplicate_name_counts(&tabs).into_iter().collect();
        counts.sort();
        let expected: Vec<_> = expected
            .iter()
            .map(|&(name, count)| (name.to_owned(), count))
            .collect();
        assert_eq!(counts, expected, "{case}");
    }
}

/// The duplicated names as the next frame gets them, against `expected`. Asked
/// for twice, so the second answer is a kept one and the next step has one to
/// make outdated.
fn assert_names(app: &ScratchpadApp, step: &str, expected: &[(&str, usize)]) {
    for _ in 0..2 {
        let names = app.state.chrome.duplicate_names.of(&app.tab_manager);
        let mut names: Vec<_> = names.iter().map(|(name, n)| (name.as_str(), *n)).collect();
        names.sort_unstable();
        assert_eq!(names, expected, "{step}");
    }
}

fn run(app: &mut ScratchpadApp, command: WorkspaceCommand) {
    handle_command(app, AppCommand::Workspace(command));
}

#[test]
fn kept_names_follow_every_way_a_tab_gets_or_loses_one() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    app.set_session_persist_on_drop(false);
    let tabs = ["a", "b", "c", "c"].map(|name| WorkspaceTab::new(note(name, name)));
    app.tab_manager.set_tabs(tabs.into(), 0);
    assert_names(&app, "tabs installed", &[("c", 2)]);

    assert!(FileController::rename_tab(&mut app, 0, "b"));
    let renamed = app.tab_manager.tabs[0].active_buffer().name.clone();
    buffer_mut(&mut app).set_name("b".into());
    assert_names(&app, "renamed", &[("b", 2), ("c", 2)]);
    assert!(FileController::rename_tab(&mut app, 1, &renamed));
    assert_names(&app, "renamed apart", &[("c", 2)]);

    // Save As gives a document the name of its file.
    let saved = root.path().join("c");
    assert!(FileController::save_as_for_test(&mut app, 0, saved));
    wait_for_background_io(&mut app);
    assert_names(&app, "saved as", &[("c", 3)]);

    close_tab(&mut app, 3);
    assert_names(&app, "closed", &[("c", 2)]);

    // A tab has the name of the file that is active in it.
    let (tab, second) = split_tab(note("d", ""), note("e", ""));
    let first = tab.layout.views()[0].id;
    let mut tabs = app.tab_manager.tabs.clone();
    tabs.extend([tab, WorkspaceTab::new(note("d", ""))]);
    app.tab_manager.set_tabs(tabs, 3);
    let with_first: &[_] = &[("c", 2), ("d", 2)];
    let with_second: &[_] = &[("c", 2)];
    for (view, expected) in [
        (first, with_first),
        (second, with_second),
        (first, with_first),
    ] {
        run(&mut app, WorkspaceCommand::ActivateView { view_id: view });
        assert_names(&app, "another view is active", expected);
    }
    close_view(&mut app, first);
    assert_names(&app, "the active file closed", with_second);

    // Three files in one tab, so that it can be taken apart again.
    for (source_index, target_index) in [(0, 2), (2, 1)] {
        let combine = WorkspaceCommand::CombineTabIntoTab {
            source_index,
            target_index,
        };
        run(&mut app, combine);
        assert_names(&app, "combined", &[]);
    }
    let index = app.tab_manager.active_tab_index;
    run(&mut app, WorkspaceCommand::PromoteTabFilesToTabs { index });
    assert_names(&app, "split into tabs", &[("c", 2)]);
    run(&mut app, WorkspaceCommand::NewTab);
    run(&mut app, WorkspaceCommand::NewTab);
    let names = app.state.chrome.duplicate_names.of(&app.tab_manager);
    assert_eq!(*names, duplicate_name_counts(&app.tab_manager.tabs));
}

#[test]
fn kept_names_follow_a_document_that_is_loaded_again_or_recovered() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    app.set_session_persist_on_drop(false);
    let path = write_file(root.path(), "file", "text");
    let tabs = vec![
        WorkspaceTab::new(disk_buffer(&path, "text")),
        WorkspaceTab::new(note("loaded", "")),
        WorkspaceTab::new(note("loaded (recovered)", "")),
    ];
    app.tab_manager.set_tabs(tabs, 0);
    assert_names(&app, "three names", &[]);

    let id = app.tab_manager.tabs[0].active_buffer().id;
    let loaded = || note("loaded", "newer text");
    let replaced = app.tab_manager.tabs[0].replace_buffer_from_loaded(id, loaded());
    assert!(replaced.is_some());
    assert_names(&app, "loaded again", &[("loaded", 2)]);
    buffer_mut(&mut app).recover_as_untitled("recovered");
    assert_names(&app, "recovered", &[("loaded (recovered)", 2)]);

    // Prepared on another thread, the text comes with its history.
    let mut prepared = loaded();
    let base = app.tab_manager.tabs[0].active_buffer().document();
    prepared.prepared_history_base = Some(base.history_token());
    let replaced = app.tab_manager.tabs[0].replace_buffer_from_loaded(id, prepared);
    assert!(replaced.is_some());
    assert_names(&app, "loaded with its history", &[("loaded", 2)]);

    // Its active file is taken out of a tab before the tab list changes.
    let (tab, active) = split_tab(note("d", ""), note("e", ""));
    let tabs = vec![tab, WorkspaceTab::new(note("d", ""))];
    app.tab_manager.set_tabs(tabs, 0);
    assert_names(&app, "a tab of two files", &[]);
    let taken = app.tab_manager.tabs[0].promote_view_to_new_tab(active);
    assert!(taken.is_some());
    assert_names(&app, "one file taken out", &[("d", 2)]);
}

/// The guard every debug build has: an answer that is not true any more is
/// not given.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "a tab was opened, closed or renamed without")]
fn a_name_changed_behind_the_count_is_noticed() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    app.set_session_persist_on_drop(false);
    let tabs = ["a", "b"].map(|name| WorkspaceTab::new(note(name, "")));
    app.tab_manager.set_tabs(tabs.into(), 0);
    assert_names(&app, "two names", &[]);
    buffer_mut(&mut app).name = "b".into();
    let _ = app.state.chrome.duplicate_names.of(&app.tab_manager);
}
