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

type App = crate::app::app_state::ScratchpadApp;

/// Tabs `a`..`e` with the Settings tab closed, so slots are tab indices.
fn five_tabs(root: &std::path::Path) -> App {
    let tabs = crate::app::app_state::test_support::named_tabs(&["a", "b", "c", "d", "e"]);
    let mut app = crate::app::app_state::test_support::test_app_with_tabs(root, tabs);
    app.state.app_settings.ui.settings_tab_open = false;
    app
}

/// The tabs, each as its file names in layout order joined by `+`.
fn tab_files(app: &App) -> String {
    let tabs = app.tab_manager.tabs.as_slice().iter().map(|tab| {
        let mut names: Vec<String> = Vec::new();
        for view in tab.ordered_view_ids_in_layout_order() {
            let name = tab.buffer_for_view(view).unwrap().name.clone();
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names.join("+")
    });
    tabs.collect::<Vec<_>>().join(" ")
}

/// The view showing `name` in the active tab.
fn view_of(app: &App, name: &str) -> crate::app::domain::ViewId {
    let tab = app.tab_manager.active_tab().unwrap();
    let mut views = tab.layout.views().iter();
    let found = views.find(|view| tab.buffer_for_view(view.id).unwrap().name == name);
    found.unwrap().id
}

/// `combine <source>.. <target>`, `promote-files <tab>`, `promote-view
/// <file>`, `new` or `drag <from> <to>`.
fn command(app: &App, text: &str) -> WorkspaceCommand {
    let words: Vec<&str> = text.split_whitespace().collect();
    let numbers: Vec<usize> = words[1..].iter().filter_map(|w| w.parse().ok()).collect();
    match words[0] {
        "combine" => WorkspaceCommand::CombineTabsIntoTab {
            source_indices: numbers[..numbers.len() - 1].to_vec(),
            target_index: numbers[numbers.len() - 1],
        },
        "combine-one" => WorkspaceCommand::CombineTabIntoTab {
            source_index: numbers[0],
            target_index: numbers[1],
        },
        "promote-files" => WorkspaceCommand::PromoteTabFilesToTabs { index: numbers[0] },
        "promote-view" => WorkspaceCommand::PromoteViewToTab {
            view_id: view_of(app, words[1]),
        },
        "new" => WorkspaceCommand::NewTab,
        "drag" => WorkspaceCommand::ReorderDisplayTab {
            from_index: numbers[0],
            to_index: numbers[1],
        },
        other => panic!("unknown command {other}"),
    }
}

/// Each row runs its setup commands and then one command on tabs `a`..`e`,
/// and checks what that command returns, the tabs and their files after
/// it, and the active tab.
#[test]
fn tab_transfer_and_order_commands() {
    for (setup, run_last, handled, files, active) in [
        ("", "combine-one 0 2", true, "b c+a d e", 1),
        ("", "combine-one 3 1", true, "a b+d c e", 1),
        ("", "combine-one 1 1", true, "a b c d e", 0),
        ("", "combine-one 0 7", true, "a b c d e", 0),
        ("", "combine 4 0 2 4 2", true, "b c+a+e d", 1),
        ("", "combine 0 5 2", true, "a b c d e", 0),
        ("", "combine 2 2 2", true, "a b c d e", 0),
        ("", "combine 0 5", true, "a b c d e", 0),
        ("combine 1 2 0", "promote-files 0", true, "a b c d e", 2),
        ("combine 1 0", "promote-files 0", true, "a+b c d e", 0),
        ("", "promote-files 9", true, "a b c d e", 0),
        ("combine 1 0", "promote-view b", true, "a c d e b", 4),
        ("", "promote-view a", true, "a b c d e", 0),
        ("", "new", true, "a b c d e Untitled", 5),
        ("", "drag 0 4", true, "b c d e a", 4),
        ("", "drag 0 5", false, "a b c d e", 0),
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut app = five_tabs(root.path());
        if !setup.is_empty() {
            let setup = command(&app, setup);
            run(&mut app, setup);
        }
        let label = format!("{setup} / {run_last}");
        let last = command(&app, run_last);
        assert_eq!(run(&mut app, last), handled, "{label}");
        assert_eq!(tab_files(&app), files, "{label}");
        assert_eq!(app.tab_manager.active_tab_index, active, "{label}");
        if run_last == "combine 4 0 2 4 2" {
            // The buffers' own order, besides their layout order.
            let tab = &app.tab_manager.tabs.as_slice()[1];
            let buffers: Vec<&str> = tab.buffers().map(|b| b.name.as_str()).collect();
            assert_eq!(buffers, ["e", "c", "a"], "{label}");
        }
    }
}

#[test]
fn split_resizes_and_closing_a_dirty_last_view_asks_first() {
    use crate::app::domain::{PaneBranch, PaneNode, PendingAction};
    let root = tempfile::tempdir().unwrap();
    let mut app = five_tabs(root.path());
    let combine = command(&app, "combine 1 0");
    run(&mut app, combine);
    for (path, ratio, resized) in [(vec![], 0.3, true), (vec![PaneBranch::First], 0.6, false)] {
        let resize = WorkspaceCommand::ResizeSplit { path, ratio };
        assert_eq!(run(&mut app, resize), resized);
    }
    let root_pane = &app.tab_manager.active_tab().unwrap().layout.root_pane;
    assert!(matches!(root_pane, PaneNode::Split { ratio, .. } if (ratio - 0.3).abs() < 1e-6));

    let b = view_of(&app, "b");
    let tab = &mut app.tab_manager.tabs.as_mut_slice()[0];
    let b_buffer = tab.buffer_for_view(b).unwrap().id;
    tab.buffer_by_id_mut(b_buffer).unwrap().is_dirty = true;
    assert!(run(&mut app, WorkspaceCommand::CloseView { view_id: b }));
    let prompt = PendingAction::CloseView {
        tab_index: 0,
        view_id: b,
    };
    assert_eq!(app.tab_manager.pending_action, Some(prompt));
    assert_eq!(tab_files(&app), "a+b c d e", "nothing closed yet");

    // Answering from another tab returns to the view before closing it.
    assert!(run(&mut app, WorkspaceCommand::ActivateTab { index: 2 }));
    super::finish_prompt(&mut app, prompt);
    assert_eq!(app.tab_manager.pending_action, None);
    let active_tab = app.tab_manager.active_tab().unwrap();
    assert_eq!(active_tab.layout.active_view_id(), b);
    assert_eq!(app.tab_manager.active_tab_index, 0);

    let close = WorkspaceCommand::RequestCloseTab { index: 2 };
    assert!(run(&mut app, close));
    let prompt = PendingAction::CloseTab(2);
    assert_eq!(app.tab_manager.pending_action, Some(prompt));
    super::finish_prompt(&mut app, prompt);
    assert_eq!(app.tab_manager.pending_action, None);

    // A prompt for a view that is not in its tab does nothing.
    let elsewhere = app.tab_manager.tabs.as_slice()[1].layout.active_view_id();
    assert!(!super::activate_pending_view_command(
        &mut app, 0, elsewhere
    ));
    assert!(!super::activate_pending_view_command(&mut app, 9, b));
}
