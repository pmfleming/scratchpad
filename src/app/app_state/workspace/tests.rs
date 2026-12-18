use super::{
    begin_tab_rename, cancel_tab_rename, commit_tab_rename, slot_for_workspace_index,
    tab_rename_draft_mut, take_tab_rename_focus_request_for_slot,
};
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::{disk_buffer, test_app_with_tabs, write_file};
use crate::app::domain::{BufferState, WorkspaceTab};
use std::path::Path;

/// Tabs `a.txt` and `b.txt` on disk, then an untitled tab.
fn rename_app(root: &Path) -> ScratchpadApp {
    let tabs = ["a.txt", "b.txt"].map(|name| {
        let path = write_file(root, name, name);
        WorkspaceTab::new(disk_buffer(&path, name))
    });
    let untitled = BufferState::new("Untitled".to_owned(), String::new(), None);
    let mut tabs = tabs.to_vec();
    tabs.push(WorkspaceTab::new(untitled));
    test_app_with_tabs(&root.join("app"), tabs)
}

fn names(app: &ScratchpadApp) -> Vec<String> {
    let tabs = app.tab_manager.tabs.as_slice().iter();
    tabs.map(|tab| tab.buffers.buffer.name.clone()).collect()
}

fn status(app: &ScratchpadApp) -> Option<&str> {
    app.state.status.current.as_ref().map(|s| s.text.as_str())
}

/// Each row renames one tab through the rename field: what the commit
/// returns, the tab names after it, the status line and the files on disk.
#[test]
fn committing_a_tab_rename() {
    struct Case {
        label: &'static str,
        tab: usize,
        before: fn(&mut ScratchpadApp, &Path),
        draft: &'static str,
        committed: bool,
        names: [&'static str; 3],
        status: Option<&'static str>,
        on_disk: &'static [&'static str],
    }
    let unchanged = |_: &mut ScratchpadApp, _: &Path| {};
    let cases = [
        Case {
            label: "empty name",
            tab: 0,
            before: unchanged,
            draft: "  ",
            committed: false,
            names: ["a.txt", "b.txt", "Untitled"],
            status: Some("Could not rename this file."),
            on_disk: &["a.txt", "b.txt"],
        },
        Case {
            label: "a path, not a name",
            tab: 0,
            before: unchanged,
            draft: "../a.txt",
            committed: false,
            names: ["a.txt", "b.txt", "Untitled"],
            status: Some("Could not rename this file."),
            on_disk: &["a.txt", "b.txt"],
        },
        Case {
            label: "same name",
            tab: 0,
            before: |app, _| {
                app.state
                    .status
                    .set_info_status_in_domain(crate::app::app_state::StatusDomain::File, "old")
            },
            draft: " a.txt ",
            committed: true,
            names: ["a.txt", "b.txt", "Untitled"],
            status: None,
            on_disk: &["a.txt", "b.txt"],
        },
        Case {
            label: "untitled gets .txt",
            tab: 2,
            before: unchanged,
            draft: "notes",
            committed: true,
            names: ["a.txt", "b.txt", "notes.txt"],
            status: Some("Renamed Untitled to notes.txt."),
            on_disk: &["a.txt", "b.txt"],
        },
        Case {
            label: "file moves on disk",
            tab: 0,
            before: unchanged,
            draft: "z.md",
            committed: true,
            names: ["z.md", "b.txt", "Untitled"],
            status: Some("Renamed a.txt to z.md."),
            on_disk: &["b.txt", "z.md"],
        },
        Case {
            label: "name of an open file",
            tab: 0,
            before: unchanged,
            draft: "b.txt",
            committed: false,
            names: ["a.txt", "b.txt", "Untitled"],
            status: Some("That file is already open."),
            on_disk: &["a.txt", "b.txt"],
        },
        Case {
            label: "settings file",
            tab: 0,
            before: |app, _| {
                app.tab_manager.tabs.as_mut_slice()[0]
                    .active_buffer_mut()
                    .is_settings_file = true;
            },
            draft: "c.txt",
            committed: false,
            names: ["a.txt", "b.txt", "Untitled"],
            status: Some("Rename is unavailable for the settings file."),
            on_disk: &["a.txt", "b.txt"],
        },
        Case {
            label: "file removed behind the editor",
            tab: 0,
            before: |_, root| std::fs::remove_file(root.join("a.txt")).unwrap(),
            draft: "c.txt",
            committed: false,
            names: ["a.txt", "b.txt", "Untitled"],
            status: Some("Could not rename this file."),
            on_disk: &["b.txt"],
        },
    ];
    for case in cases {
        let root = tempfile::tempdir().unwrap();
        let mut app = rename_app(root.path());
        (case.before)(&mut app, root.path());
        begin_tab_rename(&mut app, case.tab);
        *tab_rename_draft_mut(&mut app).unwrap() = case.draft.to_owned();

        assert_eq!(
            commit_tab_rename(&mut app),
            case.committed,
            "{}",
            case.label
        );
        assert_eq!(names(&app), case.names, "{}", case.label);
        assert_eq!(status(&app), case.status, "{}", case.label);
        assert_eq!(
            app.state.dialogs.tab_rename().is_none(),
            case.committed,
            "{}: the field closes only on success",
            case.label
        );
        let mut on_disk: Vec<_> = std::fs::read_dir(root.path())
            .unwrap()
            .filter_map(|entry| {
                let name = entry.unwrap().file_name().into_string().unwrap();
                (name != "app").then_some(name)
            })
            .collect();
        on_disk.sort();
        assert_eq!(on_disk, case.on_disk, "{}", case.label);
    }
}

#[test]
fn renamed_file_keeps_its_identity_and_an_open_name_activates_its_tab() {
    let root = tempfile::tempdir().unwrap();
    let mut app = rename_app(root.path());
    begin_tab_rename(&mut app, 0);
    *tab_rename_draft_mut(&mut app).unwrap() = "z".to_owned();
    assert!(commit_tab_rename(&mut app));
    let renamed = root.path().join("z.txt");
    assert_eq!(std::fs::read_to_string(&renamed).unwrap(), "a.txt");
    assert_eq!(
        app.tab_manager.find_tab_by_path(&renamed).map(|f| f.0),
        Some(0)
    );
    assert_eq!(
        app.tab_manager.find_tab_by_path(&root.path().join("a.txt")),
        None
    );

    begin_tab_rename(&mut app, 0);
    *tab_rename_draft_mut(&mut app).unwrap() = "b.txt".to_owned();
    assert!(!commit_tab_rename(&mut app));
    assert_eq!(app.tab_manager.active_tab_index, 1);
}

#[test]
fn the_rename_field_takes_focus_once_and_ends_with_its_tab() {
    let root = tempfile::tempdir().unwrap();
    let mut app = rename_app(root.path());
    assert!(!commit_tab_rename(&mut app), "nothing to commit");
    begin_tab_rename(&mut app, 9); // no such tab
    assert!(app.state.dialogs.tab_rename().is_none());

    begin_tab_rename(&mut app, 1);
    let (slot, other) = (
        slot_for_workspace_index(&app, 1),
        slot_for_workspace_index(&app, 0),
    );
    assert!(!take_tab_rename_focus_request_for_slot(&mut app, other));
    assert!(take_tab_rename_focus_request_for_slot(&mut app, slot));
    assert!(!take_tab_rename_focus_request_for_slot(&mut app, slot));
    super::request_tab_rename_focus(&mut app);
    assert!(take_tab_rename_focus_request_for_slot(&mut app, slot));

    cancel_tab_rename(&mut app);
    assert!(app.state.dialogs.tab_rename().is_none());
    assert!(!take_tab_rename_focus_request_for_slot(&mut app, slot));

    // A rename whose tab closed meanwhile is dropped.
    begin_tab_rename(&mut app, 2);
    app.tab_manager.close_tab_internal(2);
    assert!(!commit_tab_rename(&mut app));
    assert!(app.state.dialogs.tab_rename().is_none());
    assert_eq!(names(&app), ["a.txt", "b.txt"]);
}

/// Four tabs `a`..`d` with the Settings tab closed, so slots are tab indices.
fn four_tabs() -> (tempfile::TempDir, ScratchpadApp) {
    let root = tempfile::tempdir().unwrap();
    let tabs = crate::app::app_state::test_support::named_tabs(&["a", "b", "c", "d"]);
    let mut app = test_app_with_tabs(root.path(), tabs);
    app.state.app_settings.ui.settings_tab_open = false;
    (root, app)
}

fn selected(app: &ScratchpadApp) -> Vec<usize> {
    app.state.workspace_selection.selected_slots().collect()
}

#[test]
fn dragging_a_group_of_tabs_moves_them_together() {
    for (label, from, to, moved, order) in [
        ("two to the end", vec![0, 2], 4, true, "bdac"),
        ("duplicates collapse", vec![3, 3, 0], 2, true, "badc"),
        ("onto itself", vec![1], 1, false, "abcd"),
        ("nothing dragged", vec![], 1, false, "abcd"),
        ("source past the end", vec![0, 9], 1, false, "abcd"),
        ("target past the end", vec![0], 5, false, "abcd"),
    ] {
        let (_root, mut app) = four_tabs();
        assert_eq!(
            super::reorder_display_tab_group(&mut app, from, to),
            moved,
            "{label}"
        );
        assert_eq!(names(&app).concat(), order, "{label}");
    }
}

#[test]
fn shift_selection_extends_from_the_anchor_and_drags_the_whole_range() {
    let (_root, mut app) = four_tabs();
    super::select_only_tab_slot(&mut app, 1);
    for (label, slot, expected) in [
        ("forward", 3, vec![1, 2, 3]),
        ("backward from the same anchor", 0, vec![0, 1]),
        ("missing slot falls back to the active tab", 9, vec![0]),
    ] {
        super::select_tab_slot_range(&mut app, slot);
        assert_eq!(selected(&app), expected, "{label}");
    }
    super::select_tab_slot_range(&mut app, 2);
    assert_eq!(super::dragged_tab_slots(&app, 1), [0, 1, 2]);
    assert_eq!(super::dragged_tab_slots(&app, 3), [3], "unselected source");

    super::toggle_tab_slot_selection(&mut app, 2);
    assert_eq!(selected(&app), [0, 1]);
    super::toggle_tab_slot_selection(&mut app, 9);
    assert_eq!(
        selected(&app),
        [0],
        "a missing slot clears to the active tab"
    );
}

#[test]
fn display_names_use_the_supplied_duplicate_counts() {
    let (_root, mut app) = four_tabs();
    app.state.app_settings.ui.settings_tab_open = true;
    app.state.settings_tab_index = 0;
    let counts = std::collections::HashMap::from([("a".to_owned(), 1)]);
    let name =
        |app: &ScratchpadApp, slot| super::display_tab_name_at_slot_with_counts(app, slot, &counts);
    assert_eq!(name(&app, 0).as_deref(), Some("Settings"));
    assert_eq!(name(&app, 1), super::display_tab_name_at_slot(&app, 1));
    assert_eq!(name(&app, 1).as_deref(), Some("a"));
    assert_eq!(name(&app, 9), None);
}

mod lifecycle {
    use super::{ScratchpadApp, names, rename_app, status};
    use crate::app::app_state::test_support::wait_for_background_io;
    use crate::app::app_state::workspace::lifecycle;
    use crate::app::domain::SplitAxis;

    fn mark_dirty(app: &mut ScratchpadApp, tab: usize) {
        app.tab_manager.tabs.as_mut_slice()[tab]
            .active_buffer_mut()
            .is_dirty = true;
    }

    fn dirty(app: &ScratchpadApp) -> Vec<bool> {
        let tabs = app.tab_manager.tabs.as_slice().iter();
        tabs.map(|tab| tab.active_buffer().is_dirty).collect()
    }

    /// Save All saves each dirty file once, however many views show it, and
    /// says how many it queued; with nothing dirty it says nothing.
    #[test]
    fn save_all_counts_each_dirty_file_once() {
        for (label, dirty_tabs, message) in [
            ("nothing dirty", &[][..], None),
            ("one file in two views", &[0][..], Some("Saving 1 file.")),
            ("two files", &[0, 1][..], Some("Saving 2 files.")),
        ] {
            let root = tempfile::tempdir().unwrap();
            let mut app = rename_app(root.path());
            app.tab_manager.tabs.as_mut_slice()[0]
                .split_active_view(SplitAxis::Vertical)
                .unwrap();
            for &tab in dirty_tabs {
                mark_dirty(&mut app, tab);
            }
            app.tab_manager.active_tab_index = 2;
            lifecycle::save_all_files(&mut app);
            assert_eq!(status(&app), message, "{label}");
            assert_eq!(app.tab_manager.active_tab_index, 2, "{label}: stays put");
            wait_for_background_io(&mut app);
            assert_eq!(dirty(&app), [false, false, false], "{label}");
        }
    }

    #[test]
    fn resuming_save_all_skips_views_that_closed_or_were_saved() {
        let root = tempfile::tempdir().unwrap();
        let mut app = rename_app(root.path());
        let view = |app: &ScratchpadApp, tab: usize| {
            app.tab_manager.tabs.as_slice()[tab].layout.active_view_id()
        };
        let (a, b, untitled) = (view(&app, 0), view(&app, 1), view(&app, 2));
        mark_dirty(&mut app, 1);
        lifecycle::close_tab_internal(&mut app, 2);
        lifecycle::save_views(&mut app, vec![a, untitled, b]);
        assert_eq!(status(&app), Some("Saving 1 file."));
        wait_for_background_io(&mut app);
        assert_eq!(dirty(&app), [false, false]);
        assert!(
            lifecycle::save_file_at(&mut app, 0),
            "a clean file saves too"
        );
        wait_for_background_io(&mut app);
    }

    #[test]
    fn closing_tabs_keeps_one_recent_entry_per_file_up_to_the_limit() {
        let root = tempfile::tempdir().unwrap();
        let mut app = rename_app(root.path());
        lifecycle::perform_close_tab(&mut app, 9); // no such tab
        assert_eq!(names(&app).len(), 3);
        let a = root.path().join("a.txt");
        let others: Vec<_> = (0..12)
            .map(|i| root.path().join(format!("{i}.txt")))
            .collect();
        lifecycle::record_recently_closed_file_paths(&mut app, vec![a.clone()]);
        lifecycle::record_recently_closed_file_paths(&mut app, others);
        lifecycle::record_recently_closed_file_paths(&mut app, vec![a.clone()]);
        let recent: Vec<_> = app
            .state
            .recently_closed_files
            .iter()
            .map(|f| &f.path)
            .collect();
        assert_eq!(
            recent.len(),
            crate::app::app_state::RECENTLY_CLOSED_FILE_LIMIT
        );
        assert_eq!(recent[0], &a);
        assert_eq!(recent.iter().filter(|path| ***path == a).count(), 1);
        assert_eq!(recent[1], &root.path().join("11.txt"));
        let stored = app
            .state
            .persistence
            .settings_store
            .load()
            .unwrap()
            .unwrap();
        assert_eq!(stored.workspace.recently_closed_files.len(), recent.len());
    }

    #[test]
    fn reinstalling_an_open_archive_or_reopening_after_a_failed_restore_does_nothing() {
        let root = tempfile::tempdir().unwrap();
        let mut app = rename_app(root.path());
        let open = app.tab_manager.tabs.as_slice()[0].clone();
        assert!(!lifecycle::install_archive(&mut app, open));
        assert_eq!(names(&app), ["a.txt", "b.txt", "Untitled"]);

        app.state.persistence.session_restore_failed = true;
        lifecycle::reopen_archived_tab(&mut app, "token");
        assert!(!app.state.background_io.has_pending_background_actions());
    }

    #[test]
    fn new_tabs_go_beside_the_active_tab_when_nothing_is_selected() {
        use crate::app::services::settings_store::NewTabPlacement;
        for (placement, expected) in [
            (NewTabPlacement::BeforeSelection, 1),
            (NewTabPlacement::AfterSelection, 2),
        ] {
            let root = tempfile::tempdir().unwrap();
            let mut app = rename_app(root.path());
            app.state.app_settings.ui.settings_tab_open = false;
            app.state.app_settings.workspace.new_tab_placement = placement;
            app.tab_manager.active_tab_index = 1;
            app.state.workspace_selection = Default::default();
            assert_eq!(
                lifecycle::new_tab_insert_index(&app),
                expected,
                "{placement:?}"
            );
        }
    }

    #[test]
    fn the_user_manual_opens_only_when_its_file_exists() {
        let root = tempfile::tempdir().unwrap();
        let mut app = rename_app(root.path());
        app.state.user_manual_path = root.path().join("missing.md");
        lifecycle::open_user_manual(&mut app);
        let current = app.state.status.current.as_ref().unwrap();
        assert_eq!(current.text, "Could not open the user manual.");
        assert_eq!(
            current.detail.as_deref(),
            Some(root.path().join("missing.md").to_str().unwrap())
        );

        let manual = crate::app::app_state::test_support::write_file(root.path(), "m.md", "# M");
        app.state.user_manual_path = manual;
        crate::app::app_state::settings_controller::open_settings(&mut app);
        lifecycle::open_user_manual(&mut app);
        wait_for_background_io(&mut app);
        assert!(!crate::app::app_state::settings_state::showing_settings(
            &app
        ));
        assert_eq!(names(&app).last().map(String::as_str), Some("m.md"));
    }
}

mod history {
    use crate::app::app_state::test_support::{named_tabs, test_app_with_tabs};
    use crate::app::app_state::workspace::mutation::navigate_text_history;
    use crate::app::domain::BufferState;
    use crate::app::ui::editor_content::native_editor::{CharCursor, CursorRange};

    /// Each row edits the second tab (prefilled with `base` bytes), then
    /// steps its history from the first tab, back to before the edit or to
    /// an unknown entry, or for a buffer no tab holds: what the step
    /// returns, the status line, the active tab and the text once background
    /// work settles.
    #[test]
    fn history_steps_on_small_large_and_closed_files() {
        enum Target {
            BeforeEdit,
            Unknown,
            ClosedFile,
        }
        let large = "x".repeat(256 * 1024);
        let cases = [
            ("undo here", "", Target::BeforeEdit, false, true, None, 0),
            (
                "undo and follow",
                "",
                Target::BeforeEdit,
                true,
                true,
                None,
                1,
            ),
            (
                "large file in the background",
                &large,
                Target::BeforeEdit,
                true,
                true,
                None,
                1,
            ),
            (
                "unknown entry",
                "",
                Target::Unknown,
                true,
                false,
                Some("Text history entry conflicts with the current file contents."),
                0,
            ),
            (
                "closed file",
                "",
                Target::ClosedFile,
                true,
                false,
                Some("Text history entry belongs to a closed file."),
                0,
            ),
        ];
        for (label, base, target, follow, stepped, status, active) in cases {
            let root = tempfile::tempdir().unwrap();
            let mut app = test_app_with_tabs(root.path(), named_tabs(&["first.txt", "second.txt"]));
            let buffer = BufferState::new("second.txt".into(), base.into(), None);
            app.tab_manager.tabs.as_mut_slice()[1] = crate::app::domain::WorkspaceTab::new(buffer);
            app.tab_manager.rebuild_buffer_tab_index();
            let buffer = &mut app.tab_manager.tabs.as_mut_slice()[1].buffers.buffer;
            let before = buffer
                .document()
                .history_entries()
                .last()
                .map_or(0, |e| e.id);
            let start = CursorRange::one(CharCursor::new(0));
            buffer
                .replace_char_ranges_with_undo(&[(0..0, "new".to_owned())], start, start)
                .unwrap();
            let (id, entry) = match target {
                Target::BeforeEdit => (buffer.id, before),
                Target::Unknown => (buffer.id, 99),
                Target::ClosedFile => (BufferState::new("gone".into(), String::new(), None).id, 0),
            };

            assert_eq!(
                navigate_text_history(&mut app, id, entry, follow),
                stepped,
                "{label}"
            );
            let current = app.state.status.current.as_ref().map(|s| s.text.as_str());
            assert_eq!(current, status, "{label}");
            assert_eq!(app.tab_manager.active_tab_index, active, "{label}");
            crate::app::app_state::test_support::wait_for_background_io(&mut app);
            let text = app.tab_manager.tabs.as_slice()[1].buffers.buffer.text();
            let expected = if stepped {
                base.to_owned()
            } else {
                format!("new{base}")
            };
            assert!(text == expected, "{label}: {} bytes", text.len());
        }
    }
}
