use super::{OpenFileAliases, StreamedTabs, TabManager, WorkspaceTab};
use crate::app::app_state::test_support::{disk_buffer, split_tab, write_file};
use crate::app::domain::tab_manager::TABS_LOOKED_AT;
use crate::app::path_identity::probe_counts;
use crate::app::services::session_store::cold_tab_from_workspace_tab;
use std::fs::hard_link;
use std::path::Path;

/// A tab over the file `name`, which is written.
fn file(root: &Path, name: &str) -> WorkspaceTab {
    WorkspaceTab::new(disk_buffer(&write_file(root, name, name), name))
}

/// Installs `tab` as a restore first brings it, with the content that stays in
/// the store.
fn stream(manager: &mut TabManager, open_files: &mut OpenFileAliases, tab: &WorkspaceTab) -> bool {
    let unloaded = cold_tab_from_workspace_tab(tab);
    manager.append_restored_tab(open_files, tab.clone(), Some(unloaded))
}

fn assert_indexed(manager: &TabManager) {
    let mut rebuilt = manager.clone();
    rebuilt.rebuild_buffer_tab_index();
    assert_eq!(manager.buffer_tab_index, rebuilt.buffer_tab_index);
    assert_eq!(manager.path_tab_index, rebuilt.path_tab_index);
    assert_eq!(manager.open_files_generation, rebuilt.open_files_generation);
}

/// Marks a view of the tab at `index` as drawn; whether it still is.
fn draw(manager: &mut TabManager, index: usize) {
    let view = &mut manager.tabs[index].layout.views_mut()[0];
    view.search_highlights.ranges = std::iter::once(0..1).collect();
}

fn is_drawn(manager: &TabManager, index: usize) -> bool {
    let view = &manager.tabs[index].layout.views()[0];
    !view.search_highlights.ranges.is_empty()
}

/// The work of a restore, counted: a timing of a few hundred tabs can look
/// fine and still be cubic. Each file is looked at when its tab streams in and
/// once more at the end, and never compared with another; loading the tabs
/// looks at no file; and neither walks the other tabs.
#[test]
fn a_restore_looks_at_each_file_twice_and_at_no_other_tab() {
    const TABS: usize = 200;
    let root = tempfile::tempdir().unwrap();
    let tabs: Vec<_> = (0..TABS)
        .map(|index| match index % 3 {
            0 => WorkspaceTab::untitled(),
            _ => file(root.path(), &index.to_string()),
        })
        .collect();
    let files = tabs.iter().filter(|tab| super::has_files(tab)).count();
    let mut manager = TabManager::new();
    manager.set_tabs(vec![tabs[0].clone()], 0);
    manager.evict_inactive_tab_state();
    let mut open_files = OpenFileAliases::default();
    let _ = (probe_counts::take(), TABS_LOOKED_AT.take());
    for tab in &tabs[1..] {
        assert!(stream(&mut manager, &mut open_files, tab));
    }
    let streaming = probe_counts::take();
    assert_eq!((streaming.compared, streaming.observed), (0, files));
    assert_eq!(streaming.filesystem(), 2 * files);
    assert_indexed(&manager);
    // The next frame has nothing to clean: it leaves this tab as it is.
    draw(&mut manager, 1);
    manager.evict_inactive_tab_state();
    assert!(is_drawn(&manager, 1));

    let opened = manager.open_files_generation;
    for (index, tab) in tabs.iter().enumerate().skip(2) {
        assert!(manager.replace_restored_tabs(vec![(index, tab.clone())]));
    }
    manager.evict_inactive_tab_state();
    assert!(is_drawn(&manager, 1));
    assert_eq!(manager.open_files_generation, opened);
    assert_eq!(probe_counts::take().filesystem(), 0);
    assert_eq!(TABS_LOOKED_AT.take(), 0);
    assert_indexed(&manager);

    let saved = tabs.iter().enumerate();
    let streamed = StreamedTabs {
        saved_positions: saved
            .map(|(index, tab)| (tab.active_buffer().id, index))
            .collect(),
        open_files,
        active_was_used: false,
    };
    manager.settle_restored_tabs(&streamed, Some(5));
    let settling = probe_counts::take();
    assert_eq!((settling.compared, settling.observed), (0, files));
    assert_eq!(manager.active_tab_index, 5);
    assert_eq!(manager.tabs.len(), TABS);
}

/// A tab that is installed while it was drawn elsewhere is cleaned at once,
/// and only when it is not the one to be shown.
#[test]
fn an_installed_tab_is_cleaned_unless_it_is_active() {
    let mut manager =
        TabManager::for_test_tabs(vec![WorkspaceTab::untitled(), WorkspaceTab::untitled()]);
    manager.evict_inactive_tab_state();
    for index in [0, 1] {
        draw(&mut manager, index);
        let loaded = manager.tabs[index].clone();
        assert!(manager.replace_restored_tabs(vec![(index, loaded)]));
        assert_eq!(is_drawn(&manager, index), index == 0);
    }
    // With other tabs still to be cleaned, the next frame walks all of them.
    manager.active_tab_index = 1;
    let loaded = manager.tabs[1].clone();
    assert!(manager.replace_restored_tabs(vec![(1, loaded)]));
    assert!(is_drawn(&manager, 0));
    manager.evict_inactive_tab_state();
    assert!(!is_drawn(&manager, 0));
}

/// A loaded tab with another file than its shell is checked like a new one,
/// and unloaded tabs after one that leaves keep their own content.
#[test]
fn a_loaded_tab_with_other_files_is_checked_against_all() {
    let root = tempfile::tempdir().unwrap();
    let tabs = ["a", "b", "c", "d"].map(|name| file(root.path(), name));
    let link = root.path().join("link");
    hard_link(root.path().join("a"), &link).unwrap();
    for (path, kept) in [(link, true), (root.path().join("a"), false)] {
        let mut manager = TabManager::new();
        manager.set_tabs(tabs[..1].to_vec(), 0);
        let mut open_files = OpenFileAliases::default();
        for tab in &tabs[1..] {
            assert!(stream(&mut manager, &mut open_files, tab));
        }
        manager.active_tab_index = 3;
        let mut loaded = tabs[1].clone();
        loaded.active_buffer_mut().set_path(Some(path));
        assert_eq!(manager.replace_restored_tabs(vec![(1, loaded)]), kept);
        if kept {
            assert!(manager.tabs[1].active_buffer().path.is_none());
        }
        assert_eq!(manager.tabs.len(), if kept { 4 } else { 3 });
        assert_eq!(manager.active_tab_index, manager.tabs.len() - 1);
        assert_eq!(manager.cold_session_tabs().len(), 2);
        for (&index, unloaded) in manager.cold_session_tabs() {
            let shell = manager.tabs[index].active_buffer();
            assert_eq!(unloaded.buffers[0].id, shell.id);
        }
        assert_indexed(&manager);
    }
}

/// Which buffer has which file changes by opening, closing and renaming files
/// and by nothing else, so the watched directories follow only those.
#[test]
fn only_changes_of_the_open_files_raise_their_generation() {
    let root = tempfile::tempdir().unwrap();
    let (split, _) = split_tab(
        disk_buffer(&write_file(root.path(), "a", "a"), "a"),
        disk_buffer(&write_file(root.path(), "b", "b"), "b"),
    );
    let mut manager = TabManager::new();
    let mut change = |changes: bool, what: &str, run: &mut dyn FnMut(&mut TabManager)| {
        let before = (manager.open_files_generation, manager.path_index_generation);
        run(&mut manager);
        assert_eq!(manager.open_files_generation != before.0, changes, "{what}");
        assert!(what.starts_with("move") || manager.path_index_generation != before.1);
        assert_indexed(&manager);
    };
    let untitled = WorkspaceTab::untitled;
    change(false, "open untitled", &mut |m| m.insert_tab(0, untitled()));
    change(true, "open", &mut |m| m.insert_tab(1, split.clone()));
    change(true, "open", &mut |m| {
        let tab = file(root.path(), "c");
        assert!(m.append_restored_tab(&mut OpenFileAliases::default(), tab, None));
    });
    change(false, "move", &mut |m| assert!(m.reorder_tab(1, 0)));
    change(
        false,
        "index again",
        &mut TabManager::rebuild_buffer_tab_index,
    );
    change(false, "close untitled", &mut |m| m.close_tab_internal(1));
    change(true, "rename", &mut |m| {
        let renamed = root.path().join("renamed");
        m.tabs[0].active_buffer_mut().set_path(Some(renamed));
        m.rebuild_buffer_tab_index();
    });
    change(true, "give a file to another buffer", &mut |m| {
        let reopened = file(root.path(), "c");
        let index = m.tabs.len() - 1;
        m.tabs[index] = reopened;
        m.rebuild_buffer_tab_index();
    });
    change(true, "detach", &mut |m| {
        m.change_tab_files(0, |tab| {
            tab.active_buffer_mut().recover_as_untitled("recovered");
        });
    });
    change(true, "close", &mut |m| m.close_tab_internal(0));
}
