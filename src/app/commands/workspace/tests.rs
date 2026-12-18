use super::super::{AppCommand, WorkspaceCommand, handle_command};
use crate::app::app_state::test_support::test_app;
use crate::app::domain::{BufferState, SplitAxis, TabManager, TileDirection, WorkspaceTab};

fn run(app: &mut crate::app::app_state::ScratchpadApp, command: WorkspaceCommand) -> bool {
    handle_command(app, AppCommand::Workspace(command))
}

#[test]
fn tile_commands_report_whether_the_layout_changed() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    app.tab_manager = TabManager::for_test_tabs(vec![WorkspaceTab::new(BufferState::new(
        "note".into(),
        "text".into(),
        None,
    ))]);
    let active_view = |app: &crate::app::app_state::ScratchpadApp| {
        app.tab_manager
            .active_tab()
            .unwrap()
            .layout
            .active_view_id()
    };
    let leaf_count = |app: &crate::app::app_state::ScratchpadApp| {
        app.tab_manager.active_tab().unwrap().layout.leaf_count()
    };
    let first = active_view(&app);

    // A lone view has nowhere to move, nothing to resize and must stay open.
    let left = TileDirection::Left;
    assert!(!run(
        &mut app,
        WorkspaceCommand::MoveActiveTile { direction: left }
    ));
    assert!(!run(
        &mut app,
        WorkspaceCommand::ResizeActiveTile { direction: left }
    ));
    assert!(!run(
        &mut app,
        WorkspaceCommand::CloseView { view_id: first }
    ));

    assert!(run(
        &mut app,
        WorkspaceCommand::SplitActiveView {
            axis: SplitAxis::Vertical,
            new_view_first: false,
            ratio: 0.5,
        }
    ));
    let second = active_view(&app);
    assert_ne!(second, first);
    assert_eq!(leaf_count(&app), 2);
    assert!(run(
        &mut app,
        WorkspaceCommand::ResizeActiveTile { direction: left }
    ));
    assert!(run(
        &mut app,
        WorkspaceCommand::MoveActiveTile { direction: left }
    ));
    assert_eq!(active_view(&app), second);

    assert!(run(
        &mut app,
        WorkspaceCommand::CloseView { view_id: second }
    ));
    // The close commits once the session store has persisted it.
    super::perform_close_view_committed(&mut app, second);
    assert_eq!(leaf_count(&app), 1);
    assert_eq!(active_view(&app), first);

    for out_of_range in [
        WorkspaceCommand::ActivateTab { index: 5 },
        WorkspaceCommand::RequestCloseTab { index: 5 },
        WorkspaceCommand::ReorderTab {
            from_index: 0,
            to_index: 5,
        },
    ] {
        assert!(!run(&mut app, out_of_range));
    }
}

#[test]
fn combining_tabs_from_both_sides_of_the_target_ignores_bad_indices() {
    let root = tempfile::tempdir().unwrap();
    let mut app = crate::app::app_state::test_support::test_app_with_tabs(
        root.path(),
        crate::app::app_state::test_support::named_tabs(&["a", "b", "c", "d", "e"]),
    );
    let names = |app: &crate::app::app_state::ScratchpadApp| -> Vec<Vec<String>> {
        let tabs = app.tab_manager.tabs.as_slice().iter();
        tabs.map(|tab| tab.buffers().map(|b| b.name.clone()).collect())
            .collect()
    };
    let before = names(&app);
    for (source_indices, target_index) in [(vec![0, 5], 2), (vec![2, 2], 2), (vec![0], 5)] {
        run(
            &mut app,
            WorkspaceCommand::CombineTabsIntoTab {
                source_indices,
                target_index,
            },
        );
        assert_eq!(names(&app), before);
    }

    let source_indices = vec![4, 0, 2, 4];
    run(
        &mut app,
        WorkspaceCommand::CombineTabsIntoTab {
            source_indices,
            target_index: 2,
        },
    );
    assert_eq!(names(&app), [vec!["b"], vec!["e", "c", "a"], vec!["d"]]);
    assert_eq!(app.tab_manager.active_tab_index, 1);
}

type App = crate::app::app_state::ScratchpadApp;

/// Tabs `a`..`d` with the Settings tab closed, so slots are tab indices.
fn four_tabs(root: &std::path::Path) -> App {
    let tabs = crate::app::app_state::test_support::named_tabs(&["a", "b", "c", "d"]);
    let mut app = crate::app::app_state::test_support::test_app_with_tabs(root, tabs);
    app.state.app_settings.ui.settings_tab_open = false;
    app
}

/// Each tab's file names in layout order, joined by `+`.
fn tab_files(app: &App) -> Vec<String> {
    let tabs = app.tab_manager.tabs.as_slice().iter();
    tabs.map(|tab| {
        let ids = tab.ordered_view_ids_in_layout_order();
        let mut names: Vec<String> = Vec::new();
        for view in ids {
            let name = tab.buffer_for_view(view).unwrap().name.clone();
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names.join("+")
    })
    .collect()
}

fn combine(app: &mut App, source_indices: Vec<usize>, target_index: usize) {
    run(
        app,
        WorkspaceCommand::CombineTabsIntoTab {
            source_indices,
            target_index,
        },
    );
}

/// The view showing `name` in the active tab.
fn view_of(app: &App, name: &str) -> crate::app::domain::ViewId {
    let tab = app.tab_manager.active_tab().unwrap();
    let mut views = tab.layout.views().iter();
    views
        .find(|view| tab.buffer_for_view(view.id).unwrap().name == name)
        .unwrap()
        .id
}

/// Each row prepares tabs `a`..`d`, runs one command, and checks what it
/// returns, the tabs and their files after it, and the active tab.
#[test]
fn tab_transfer_and_order_commands() {
    type Setup = fn(&mut App) -> WorkspaceCommand;
    let cases: [(&str, Setup, bool, &[&str], usize); 12] = [
        (
            "combine a into c",
            |_| WorkspaceCommand::CombineTabIntoTab {
                source_index: 0,
                target_index: 2,
            },
            true,
            &["b", "c+a", "d"],
            1,
        ),
        (
            "combine d into b",
            |_| WorkspaceCommand::CombineTabIntoTab {
                source_index: 3,
                target_index: 1,
            },
            true,
            &["a", "b+d", "c"],
            1,
        ),
        (
            "combine a tab with itself",
            |_| WorkspaceCommand::CombineTabIntoTab {
                source_index: 1,
                target_index: 1,
            },
            true,
            &["a", "b", "c", "d"],
            0,
        ),
        (
            "combine past the end",
            |_| WorkspaceCommand::CombineTabIntoTab {
                source_index: 0,
                target_index: 7,
            },
            true,
            &["a", "b", "c", "d"],
            0,
        ),
        (
            "three files become tabs again",
            |app| {
                combine(app, vec![1, 2], 0);
                WorkspaceCommand::PromoteTabFilesToTabs { index: 0 }
            },
            true,
            &["a", "b", "c", "d"],
            2,
        ),
        (
            "two files stay together",
            |app| {
                combine(app, vec![1], 0);
                WorkspaceCommand::PromoteTabFilesToTabs { index: 0 }
            },
            true,
            &["a+b", "c", "d"],
            0,
        ),
        (
            "promote past the end",
            |_| WorkspaceCommand::PromoteTabFilesToTabs { index: 9 },
            true,
            &["a", "b", "c", "d"],
            0,
        ),
        (
            "one view becomes a tab",
            |app| {
                combine(app, vec![1], 0);
                WorkspaceCommand::PromoteViewToTab {
                    view_id: view_of(app, "b"),
                }
            },
            true,
            &["a", "c", "d", "b"],
            3,
        ),
        (
            "a lone view stays",
            |app| WorkspaceCommand::PromoteViewToTab {
                view_id: view_of(app, "a"),
            },
            true,
            &["a", "b", "c", "d"],
            0,
        ),
        (
            "new tab",
            |_| WorkspaceCommand::NewTab,
            true,
            &["a", "b", "c", "d", "Untitled"],
            4,
        ),
        (
            "drag a slot to the end",
            |_| WorkspaceCommand::ReorderDisplayTab {
                from_index: 0,
                to_index: 3,
            },
            true,
            &["b", "c", "d", "a"],
            3,
        ),
        (
            "drag a slot past the end",
            |_| WorkspaceCommand::ReorderDisplayTab {
                from_index: 0,
                to_index: 4,
            },
            false,
            &["a", "b", "c", "d"],
            0,
        ),
    ];
    for (label, setup, handled, files, active) in cases {
        let root = tempfile::tempdir().unwrap();
        let mut app = four_tabs(root.path());
        let command = setup(&mut app);
        assert_eq!(run(&mut app, command), handled, "{label}");
        assert_eq!(tab_files(&app), files, "{label}");
        assert_eq!(app.tab_manager.active_tab_index, active, "{label}");
    }
}

#[test]
fn split_resizes_and_closing_a_dirty_last_view_asks_first() {
    use crate::app::domain::PendingAction;
    let root = tempfile::tempdir().unwrap();
    let mut app = four_tabs(root.path());
    combine(&mut app, vec![1], 0);
    let ratio = |app: &App| match &app.tab_manager.active_tab().unwrap().layout.root_pane {
        crate::app::domain::PaneNode::Split { ratio, .. } => *ratio,
        crate::app::domain::PaneNode::Leaf { .. } => f32::NAN,
    };
    assert!(run(
        &mut app,
        WorkspaceCommand::ResizeSplit {
            path: Vec::new(),
            ratio: 0.3,
        }
    ));
    assert!((ratio(&app) - 0.3).abs() < 1e-6);
    let missing_branch = vec![crate::app::domain::PaneBranch::First];
    assert!(!run(
        &mut app,
        WorkspaceCommand::ResizeSplit {
            path: missing_branch,
            ratio: 0.6,
        }
    ));

    let b = view_of(&app, "b");
    let b_buffer = app.tab_manager.tabs.as_slice()[0]
        .buffer_for_view(b)
        .unwrap()
        .id;
    let tab = &mut app.tab_manager.tabs.as_mut_slice()[0];
    tab.buffer_by_id_mut(b_buffer).unwrap().is_dirty = true;
    assert!(run(&mut app, WorkspaceCommand::CloseView { view_id: b }));
    let prompt = PendingAction::CloseView {
        tab_index: 0,
        view_id: b,
    };
    assert_eq!(app.tab_manager.pending_action, Some(prompt));
    assert_eq!(tab_files(&app), ["a+b", "c", "d"], "nothing closed yet");

    // Answering from another tab returns to the view before closing it.
    assert!(run(&mut app, WorkspaceCommand::ActivateTab { index: 2 }));
    super::finish_prompt(&mut app, prompt);
    assert_eq!(app.tab_manager.pending_action, None);
    assert_eq!(app.tab_manager.active_tab_index, 0);
    assert_eq!(
        app.tab_manager
            .active_tab()
            .unwrap()
            .layout
            .active_view_id(),
        b
    );

    assert!(run(
        &mut app,
        WorkspaceCommand::RequestCloseTab { index: 2 }
    ));
    assert_eq!(
        app.tab_manager.pending_action,
        Some(PendingAction::CloseTab(2))
    );
    super::finish_prompt(&mut app, PendingAction::CloseTab(2));
    assert_eq!(app.tab_manager.pending_action, None);

    // A prompt for a view that is not in its tab does nothing.
    let elsewhere = app.tab_manager.tabs.as_slice()[1].layout.active_view_id();
    assert!(!super::activate_pending_view_command(
        &mut app, 0, elsewhere
    ));
    assert!(!super::activate_pending_view_command(&mut app, 9, b));
}
