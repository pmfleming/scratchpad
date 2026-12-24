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

/// Each row prepares tab `tab` (`settings`: it is the settings file;
/// `gone`: its file was removed behind the editor; `status`: a status line
/// is showing), commits `draft` in its rename field and checks the status
/// line, the tab names (empty: unchanged), the files on disk, and that the
/// field closes exactly when the rename succeeds.
#[test]
fn committing_a_tab_rename() {
    const BAD: &str = "Could not rename this file.";
    const OPEN: &str = "That file is already open.";
    const SETTINGS: &str = "Rename is unavailable for the settings file.";
    const AB: &str = "a.txt b.txt";
    for (tab, setup, draft, line, renamed, disk) in [
        (0, "", "  ", BAD, "", AB),
        (0, "", "../a.txt", BAD, "", AB),
        (0, "status", " a.txt ", "", "", AB),
        (
            2,
            "",
            "notes",
            "Renamed Untitled to notes.txt.",
            "a.txt b.txt notes.txt",
            AB,
        ),
        (
            0,
            "",
            "z.md",
            "Renamed a.txt to z.md.",
            "z.md b.txt Untitled",
            "b.txt z.md",
        ),
        (0, "", "b.txt", OPEN, "", AB),
        (0, "settings", "c.txt", SETTINGS, "", AB),
        (0, "gone", "c.txt", BAD, "", "b.txt"),
    ] {
        let label = format!("{setup} {draft:?}");
        let root = tempfile::tempdir().unwrap();
        let mut app = rename_app(root.path());
        match setup {
            "settings" => {
                app.tab_manager.tabs.as_mut_slice()[0]
                    .active_buffer_mut()
                    .is_settings_file = true;
            }
            "gone" => std::fs::remove_file(root.path().join("a.txt")).unwrap(),
            "status" => app
                .state
                .status
                .set_info_status_in_domain(crate::app::app_state::StatusDomain::File, "old"),
            _ => {}
        }
        begin_tab_rename(&mut app, tab);
        *tab_rename_draft_mut(&mut app).unwrap() = draft.to_owned();

        let committed = line.is_empty() || line.starts_with("Renamed");
        assert_eq!(commit_tab_rename(&mut app), committed, "{label}");
        assert_eq!(status(&app).unwrap_or(""), line, "{label}");
        let renamed = if renamed.is_empty() {
            "a.txt b.txt Untitled"
        } else {
            renamed
        };
        assert_eq!(names(&app).join(" "), renamed, "{label}");
        let closed = app.state.dialogs.tab_rename().is_none();
        assert_eq!(
            closed, committed,
            "{label}: the field closes only on success"
        );
        let mut on_disk: Vec<_> = std::fs::read_dir(root.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != "app")
            .collect();
        on_disk.sort();
        assert_eq!(on_disk.join(" "), disk, "{label}");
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
        lifecycle::close_tabs_internal(&mut app, &[2]);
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
            app.state.workspace_selection =
                crate::app::app_state::workspace::WorkspaceSelectionState::default();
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
    use crate::app::domain::{BufferState, CharCursor, CursorRange, WorkspaceTab};

    /// Each row edits the second tab (prefilled with `bytes` bytes), then
    /// steps its history from the first tab to `target` (`before` the edit,
    /// an `unknown` entry, or a `closed` buffer no tab holds), following
    /// focus or not. A step that succeeds shows no status, reverts the edit
    /// once background work settles and, when following, activates the
    /// second tab. (Following across split views is checked in
    /// `mutation::tests`.)
    #[test]
    fn history_steps_on_small_large_and_closed_files() {
        const CONFLICT: &str = "Text history entry conflicts with the current file contents.";
        const CLOSED: &str = "Text history entry belongs to a closed file.";
        for (bytes, target, follow, line) in [
            (0, "before", false, ""),
            (256 * 1024, "before", true, ""),
            (0, "unknown", true, CONFLICT),
            (0, "closed", true, CLOSED),
        ] {
            let label = format!("{bytes} bytes, {target}");
            let root = tempfile::tempdir().unwrap();
            let mut app = test_app_with_tabs(root.path(), named_tabs(&["one", "two"]));
            let base = "x".repeat(bytes);
            let tab = WorkspaceTab::new(BufferState::new("two".into(), base.clone(), None));
            app.tab_manager.tabs.as_mut_slice()[1] = tab;
            app.tab_manager.rebuild_buffer_tab_index();
            let buffer = &mut app.tab_manager.tabs.as_mut_slice()[1].buffers.buffer;
            let before = buffer
                .document()
                .history_entries()
                .last()
                .map_or(0, |e| e.id);
            let start = CursorRange::one(CharCursor::new(0));
            let edit = [(0..0, "new".to_owned())];
            buffer
                .replace_char_ranges_with_undo(&edit, start, start)
                .unwrap();
            let (id, entry) = match target {
                "before" => (buffer.id, before),
                "unknown" => (buffer.id, 99),
                _ => (BufferState::new("gone".into(), String::new(), None).id, 0),
            };

            let stepped = line.is_empty();
            assert_eq!(
                navigate_text_history(&mut app, id, entry, follow),
                stepped,
                "{label}"
            );
            let current = app
                .state
                .status
                .current
                .as_ref()
                .map_or("", |s| s.text.as_str());
            assert_eq!(current, line, "{label}");
            let active = usize::from(follow && stepped);
            assert_eq!(app.tab_manager.active_tab_index, active, "{label}");
            crate::app::app_state::test_support::wait_for_background_io(&mut app);
            let text = app.tab_manager.tabs.as_slice()[1].buffers.buffer.text();
            let expected = if stepped { base } else { format!("new{base}") };
            assert!(text == expected, "{label}: {} bytes", text.len());
        }
    }
}
