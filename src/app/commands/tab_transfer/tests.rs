use super::super::{AppCommand, WorkspaceCommand, handle_command};
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::test_app;
use crate::app::domain::{BufferState, PaneNode, SplitAxis, WorkspaceTab};
use crate::app::services::session_manager;

fn note(index: usize) -> BufferState {
    BufferState::new(
        format!("note-{index}"),
        format!("text of note {index}"),
        None,
    )
}

/// Every tab's documents in order: their stored ids and texts.
type TabTexts = Vec<Vec<(String, String)>>;

fn texts(tabs: &[WorkspaceTab]) -> TabTexts {
    tabs.iter()
        .map(|tab| {
            let mut texts: Vec<_> = tab
                .buffers()
                .map(|buffer| (buffer.temp_id.clone(), buffer.text()))
                .collect();
            texts.sort();
            texts
        })
        .collect()
}

/// An app partway through restoring `tabs`: those from `first_cold` on are
/// shells whose text is still only in the store, but for the active one, which
/// is the first or, when that is to be unloaded, the last.
fn partly_loaded_app(
    root: &std::path::Path,
    tabs: Vec<WorkspaceTab>,
    first_cold: usize,
) -> ScratchpadApp {
    let mut app = test_app(root);
    let store = app.state.persistence.session_store.clone();
    let active = if first_cold == 0 { tabs.len() - 1 } else { 0 };
    store.persist(&tabs, active, 16.0, false).unwrap();
    let mut shells = Vec::new();
    let on_tab = |index, tab, cold| {
        shells.push((index, tab, cold));
        true
    };
    store.load_streaming(|_, _| true, on_tab).unwrap();
    shells.sort_by_key(|(index, _, _)| *index);
    let (installed, cold): (Vec<_>, Vec<_>) =
        shells.into_iter().map(|(_, tab, cold)| (tab, cold)).unzip();
    app.tab_manager.set_tabs(installed, active);
    for (index, cold) in cold.into_iter().enumerate() {
        if let Some(cold) = cold {
            app.tab_manager.set_cold_session_tab(index, cold);
        }
        if index < first_cold {
            app.hydrate_tab_if_needed(index);
        }
    }
    let unloaded = tabs.len() - first_cold.max(1);
    assert_eq!(app.tab_manager.cold_session_tabs().len(), unloaded);
    app
}

fn run(app: &mut ScratchpadApp, command: WorkspaceCommand) {
    handle_command(app, AppCommand::Workspace(command));
}

/// Combining one tab and combining several are two commands.
fn combine(sources: &[usize], target_index: usize) -> WorkspaceCommand {
    match *sources {
        [source_index] => WorkspaceCommand::CombineTabIntoTab {
            source_index,
            target_index,
        },
        _ => WorkspaceCommand::CombineTabsIntoTab {
            source_indices: sources.to_vec(),
            target_index,
        },
    }
}

/// Saves the session and returns what a restart would load.
fn saved_texts(app: &mut ScratchpadApp) -> TabTexts {
    session_manager::persist_session_now(app).unwrap();
    let store = app.state.persistence.session_store.clone();
    texts(&store.load().unwrap().unwrap().tabs)
}

/// The tabs of `before`, the listed ones joined into one tab per group.
fn grouped(before: &TabTexts, groups: &[&[usize]]) -> TabTexts {
    groups
        .iter()
        .map(|group| {
            let mut joined: Vec<_> = group.iter().flat_map(|&tab| before[tab].clone()).collect();
            joined.sort();
            joined
        })
        .collect()
}

/// Source tabs, the target, and the tabs joined in each tab afterwards.
type CombineCase = (&'static [usize], usize, &'static [&'static [usize]]);

#[test]
fn moving_tabs_keeps_every_unloaded_tab_with_its_own_text() {
    let cases: [CombineCase; 5] = [
        (&[0], 1, &[&[0, 1], &[2], &[3], &[4], &[5]]),
        (&[0, 1], 3, &[&[2], &[0, 1, 3], &[4], &[5]]),
        // Unloaded tabs taking part themselves.
        (&[4], 2, &[&[0], &[1], &[2, 4], &[3], &[5]]),
        (&[2, 5], 0, &[&[0, 2, 5], &[1], &[3], &[4]]),
        (&[0], 5, &[&[1], &[2], &[3], &[4], &[0, 5]]),
    ];
    for (sources, target, groups) in cases {
        let root = tempfile::tempdir().unwrap();
        let tabs: Vec<_> = (0..6).map(|index| WorkspaceTab::new(note(index))).collect();
        let expected = grouped(&texts(&tabs), groups);
        let mut app = partly_loaded_app(root.path(), tabs, 2);
        let label = format!("{sources:?} into {target}");
        run(&mut app, combine(sources, target));
        assert_eq!(saved_texts(&mut app), expected, "saved after {label}");
        for index in 0..app.tab_manager.tabs.len() {
            app.hydrate_tab_if_needed(index);
        }
        assert_eq!(
            texts(&app.tab_manager.tabs),
            expected,
            "loaded after {label}"
        );
    }
}

/// A tab of three files, then three tabs of one.
fn split_tab_and_three_more() -> Vec<WorkspaceTab> {
    let mut split = WorkspaceTab::new(note(0));
    for index in 1..3 {
        split
            .open_buffer_as_split(note(index), SplitAxis::Vertical, false, 0.5)
            .unwrap();
    }
    let single = (3..6).map(|index| WorkspaceTab::new(note(index)));
    std::iter::once(split).chain(single).collect()
}

#[test]
fn promoting_files_keeps_every_unloaded_tab_with_its_own_text() {
    // The split tab loaded, or itself still unloaded.
    for first_cold in [1, 0] {
        let root = tempfile::tempdir().unwrap();
        let tabs = split_tab_and_three_more();
        let mut expected = texts(&tabs);
        let split = expected.remove(0);
        for document in split.into_iter().rev() {
            expected.insert(0, vec![document]);
        }
        expected.sort();
        let mut app = partly_loaded_app(root.path(), tabs, first_cold);
        run(
            &mut app,
            WorkspaceCommand::PromoteTabFilesToTabs { index: 0 },
        );
        let mut saved = saved_texts(&mut app);
        let order: Vec<_> = saved[3..].iter().map(|tab| tab[0].1.clone()).collect();
        assert_eq!(
            order,
            ["text of note 3", "text of note 4", "text of note 5"],
            "first unloaded tab {first_cold}"
        );
        saved.sort();
        assert_eq!(saved, expected, "first unloaded tab {first_cold}");
    }
}

/// Combining needs a leaf in the target's layout for its active view. A
/// layout without one refuses the tabs and changes nothing.
#[test]
fn a_combine_with_no_place_in_the_layout_leaves_every_tab_alone() {
    for sources in [&[2][..], &[0, 2]] {
        for broken in [1, 2] {
            let root = tempfile::tempdir().unwrap();
            let mut app = test_app(root.path());
            let tabs = (0..3).map(|index| WorkspaceTab::new(note(index)));
            app.tab_manager.set_tabs(tabs.collect(), 2);
            let missing = app.tab_manager.tabs[broken].layout.active_view_id() + 1_000;
            app.tab_manager.tabs[broken].layout.root_pane = PaneNode::leaf(missing);
            let before = texts(&app.tab_manager.tabs);
            let active_views = |app: &ScratchpadApp| -> Vec<_> {
                let tabs = app.tab_manager.tabs.iter();
                tabs.map(|tab| tab.layout.active_view_id()).collect()
            };
            let views = active_views(&app);
            let label = format!("tab {broken} without a leaf, {sources:?} into 1");
            run(&mut app, combine(sources, 1));
            assert_eq!(texts(&app.tab_manager.tabs), before, "{label}");
            assert_eq!(active_views(&app), views, "{label}");
            assert_eq!(app.tab_manager.active_tab_index, 2, "{label}");
            for tab in &before {
                let id = |b: &&BufferState| b.temp_id == tab[0].0;
                let buffer = app
                    .tab_manager
                    .tabs
                    .iter()
                    .flat_map(|t| t.buffers())
                    .find(id);
                let index = app.tab_manager.tab_index_for_buffer(buffer.unwrap().id);
                assert!(index.is_some(), "{label}");
            }
        }
    }
}

#[test]
fn a_tab_that_cannot_be_loaded_is_not_combined_or_split() {
    use crate::app::services::session_store::SessionStore;
    let root = tempfile::tempdir().unwrap();
    let mut app = partly_loaded_app(root.path(), split_tab_and_three_more(), 1);
    // A split tab that is itself unloaded, and a store without any of them.
    let mut tabs = app.tab_manager.tabs.clone();
    tabs.rotate_left(1);
    let cold = app.tab_manager.cold_session_tabs()[&1].clone();
    let split = crate::app::services::session_store::cold_tab_from_workspace_tab(&tabs[3]);
    app.tab_manager.set_tabs(tabs, 1);
    app.tab_manager.set_cold_session_tab(0, cold);
    app.tab_manager.set_cold_session_tab(3, split);
    app.state.persistence.session_store = SessionStore::new(root.path().join("elsewhere"));

    let layouts = |app: &ScratchpadApp| -> Vec<_> {
        let tabs = app.tab_manager.tabs.iter();
        tabs.map(|tab| {
            (
                tab.layout_id,
                tab.layout.active_view_id(),
                tab.buffers().count(),
            )
        })
        .collect()
    };
    let before = layouts(&app);
    for command in [
        combine(&[0], 1),
        combine(&[1], 0),
        combine(&[0, 2], 1),
        combine(&[1, 2], 3),
        WorkspaceCommand::PromoteTabFilesToTabs { index: 3 },
    ] {
        app.state.status.current = None;
        run(&mut app, command);
        assert!(
            app.state.status.current.is_some(),
            "the failure is reported"
        );
        assert_eq!(layouts(&app), before);
        assert_eq!(app.tab_manager.active_tab_index, 1);
        let mut unloaded: Vec<_> = app.tab_manager.cold_session_tabs().keys().collect();
        unloaded.sort();
        assert_eq!(unloaded, [&0, &3]);
    }
}
