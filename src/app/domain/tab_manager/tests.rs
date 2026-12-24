use super::{TabManager, WorkspaceTab};
use crate::app::app_state::test_support::{disk_buffer, write_file};
use crate::app::domain::{BufferId, BufferState, SplitAxis};

fn tab(name: &str) -> WorkspaceTab {
    WorkspaceTab::new(BufferState::new(name.to_owned(), String::new(), None))
}

fn disk_tab(path: &std::path::Path, text: &str) -> WorkspaceTab {
    WorkspaceTab::new(disk_buffer(path, text))
}

#[test]
fn path_owner_rechecks_hard_links_after_replacement() {
    let root = tempfile::tempdir().unwrap();
    let original = write_file(root.path(), "original", "original");
    let alias = root.path().join("alias");
    std::fs::hard_link(&original, &alias).unwrap();
    let mut manager = TabManager::new();
    manager.set_tabs(vec![disk_tab(&original, "original")], 0);
    assert!(manager.find_tab_by_path(&alias).is_some());
    std::fs::remove_file(&original).unwrap();
    std::fs::write(&original, "replacement").unwrap();
    assert!(manager.find_tab_by_path(&alias).is_none());
    assert!(manager.find_tab_by_path(&original).is_some());
}

/// The direction a remembered identity gets wrong: `a` is replaced after it was
/// opened by a file that already has a second name `b` (as saving over it from
/// elsewhere can), so `b` is now the open file and must not open a second time.
#[test]
fn a_replaced_file_is_found_by_the_other_name_of_its_replacement() {
    let root = tempfile::tempdir().unwrap();
    let a = write_file(root.path(), "a", "first");
    let mut manager = TabManager::new();
    manager.set_tabs(vec![tab("other"), disk_tab(&a, "first")], 0);
    let staged = write_file(root.path(), "staged", "second");
    let b = root.path().join("b");
    std::fs::hard_link(&staged, &b).unwrap();
    assert!(manager.find_tab_by_path(&b).is_none());
    std::fs::rename(&staged, &a).unwrap();
    assert_eq!(manager.find_tab_by_path(&b).unwrap().0, 1);
}

#[test]
fn restored_aliases_keep_independent_edits_as_recovered_copies() {
    let root = tempfile::tempdir().unwrap();
    let a = write_file(root.path(), "a", "disk");
    let b = root.path().join("b");
    std::fs::hard_link(&a, &b).unwrap();
    let mut manager = TabManager::new();
    manager.set_tabs(
        vec![disk_tab(&a, "first edits"), disk_tab(&b, "second edits")],
        0,
    );
    assert_eq!(manager.tabs.len(), 2);
    assert_eq!(manager.tabs[0].active_buffer().text(), "first edits");
    let recovered = manager.tabs[1].active_buffer();
    assert_eq!(recovered.text(), "second edits");
    assert!(recovered.path.is_none());
    assert!(recovered.is_dirty);
    assert_eq!(manager.find_tab_by_path(&b).unwrap().0, 0);
}

#[cfg(unix)]
#[test]
fn path_owner_does_not_trust_a_retargeted_symlink_cache() {
    let root = tempfile::tempdir().unwrap();
    let a = write_file(root.path(), "a", "a");
    let b = write_file(root.path(), "b", "b");
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&a, &link).unwrap();
    let mut manager = TabManager::new();
    manager.set_tabs(vec![disk_tab(&link, "a")], 0);
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&b, &link).unwrap();
    assert!(manager.find_tab_by_path(&a).is_none());
    assert!(manager.find_tab_by_path(&b).is_some());
    manager.append_tab(disk_tab(&a, "a"));
    assert_eq!(manager.find_tab_by_path(&a).unwrap().0, 1);
}

fn assert_buffer_slots(manager: &TabManager, expected: &[Vec<BufferId>]) {
    for (index, ids) in expected.iter().enumerate() {
        for id in ids {
            assert_eq!(manager.tab_index_for_buffer(*id), Some(index));
        }
    }
    assert_eq!(
        manager.buffer_tab_index.len(),
        expected.iter().map(Vec::len).sum::<usize>()
    );
}

#[test]
fn buffer_tab_index_tracks_tab_mutations() {
    let first = tab("first.txt");
    let first_id = first.active_buffer().id;

    let mut second = tab("second.txt");
    let second_id = second.active_buffer().id;
    let split_buffer = BufferState::new("split.txt".to_owned(), String::new(), None);
    let split_id = split_buffer.id;
    second
        .open_buffer_as_split(split_buffer, SplitAxis::Vertical, true, 0.5)
        .unwrap();

    let mut manager = TabManager::new();
    manager.set_tabs(vec![first, second], 0);
    let mut expected = vec![vec![first_id], vec![second_id, split_id]];
    assert_buffer_slots(&manager, &expected);

    let restored = tab("restored.txt");
    expected.push(vec![restored.active_buffer().id]);
    assert!(manager.append_restored_tab(&mut super::OpenFileAliases::default(), restored, None));
    assert_eq!(manager.active_tab_index, 0);
    assert_buffer_slots(&manager, &expected);

    let appended = tab("appended.txt");
    expected.push(vec![appended.active_buffer().id]);
    manager.append_tab(appended);
    assert_eq!(manager.active_tab_index, 3);
    assert_buffer_slots(&manager, &expected);

    let inserted = tab("inserted.txt");
    expected.insert(1, vec![inserted.active_buffer().id]);
    manager.insert_tab(1, inserted);
    assert_buffer_slots(&manager, &expected);

    assert!(manager.reorder_tab(2, 0));
    let moved = expected.remove(2);
    expected.insert(0, moved);
    assert_buffer_slots(&manager, &expected);

    manager.close_tab_internal(0);
    expected.remove(0);
    assert_buffer_slots(&manager, &expected);
}

#[test]
fn closing_last_tab_leaves_empty_workspace_and_indices() {
    let mut manager = TabManager::new();
    manager.close_tab_internal(0);

    assert!(manager.tabs.is_empty());
    assert!(manager.active_tab().is_none());
    assert_eq!(manager.active_tab_index, 0);
    assert!(manager.buffer_tab_index.is_empty());
    assert!(manager.path_tab_index.is_empty());
    assert!(manager.cold_session_tabs.is_empty());
    assert!(manager.session_dirty);

    manager.create_untitled_tab();
    assert_eq!(manager.tabs.len(), 1);
    assert!(manager.active_tab().is_some());
}

#[test]
fn path_index_tracks_open_file_owners() {
    let directory = tempfile::tempdir().unwrap();
    let first_path = write_file(directory.path(), "first.txt", "first");
    let second_path = write_file(directory.path(), "second.txt", "second");

    let first = disk_tab(&first_path, "first");
    let first_view = first.layout.active_view_id();
    let second = disk_tab(&second_path, "second");
    let second_view = second.layout.active_view_id();
    let mut manager = TabManager::new();
    manager.set_tabs(vec![first, second], 0);

    assert_eq!(manager.find_tab_by_path(&first_path), Some((0, first_view)));
    assert_eq!(
        manager.find_tab_by_path(&second_path),
        Some((1, second_view))
    );

    assert!(manager.reorder_tab(0, 1));
    assert_eq!(manager.find_tab_by_path(&first_path), Some((1, first_view)));
    assert_eq!(
        manager.find_tab_by_path(&second_path),
        Some((0, second_view))
    );
    assert!(manager.reorder_tab(1, 0));

    manager.close_tab_internal(0);

    assert_eq!(manager.find_tab_by_path(&first_path), None);
    assert_eq!(
        manager.find_tab_by_path(&second_path),
        Some((0, second_view))
    );
}

#[test]
fn set_tabs_dedupes_duplicate_restored_paths() {
    let directory = tempfile::tempdir().unwrap();
    let path = write_file(directory.path(), "shared.txt", "shared");
    let first = disk_tab(&path, "first");
    let first_view = first.layout.active_view_id();
    let second = disk_tab(&path, "second");

    let mut manager = TabManager::new();
    manager.set_tabs(vec![first, second], 0);

    assert_eq!(manager.tabs.as_slice().len(), 1);
    assert_eq!(manager.find_tab_by_path(&path), Some((0, first_view)));
    assert_eq!(
        manager
            .tabs
            .as_slice()
            .iter()
            .flat_map(|tab| tab.buffers())
            .filter(|buffer| buffer.path.as_deref() == Some(path.as_path()))
            .count(),
        1
    );
}

/// A tab holds its buffer and views by value. Splitting a view moves the
/// view (built, then pushed into the tab's list, which reallocates), and
/// reordering or restoring tabs moves whole tabs: thousands of them at a
/// time in a large session, so a few bytes more per value show as time in
/// the tab and split probes. A field added to these types fails this test
/// first; one that only a drawn view or an edited document needs belongs
/// behind the pointer that type already has (`LayoutCache`'s drawn state,
/// `TextDocument`'s edit logs). Measured on 64-bit Linux, where the probes
/// run; other targets lay out some standard types differently.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[test]
fn tabs_views_and_buffers_are_no_larger_than_measured() {
    use crate::app::domain::view::LayoutCache;
    use crate::app::domain::{EditorViewState, PaneNode, TextDocument};
    use std::mem::size_of;
    for (label, size, limit) in [
        ("EditorViewState", size_of::<EditorViewState>(), 712),
        ("LayoutCache", size_of::<LayoutCache>(), 40),
        ("WorkspaceTab", size_of::<WorkspaceTab>(), 920),
        ("BufferState", size_of::<BufferState>(), 832),
        ("TextDocument", size_of::<TextDocument>(), 264),
        ("PaneNode", size_of::<PaneNode>(), 24),
    ] {
        assert!(size <= limit, "{label}: {size} bytes, at most {limit}");
    }
}

/// Taking tabs out and putting tabs in leaves the indexes as a full rebuild
/// would make them, and each unloaded content with its own tab.
#[test]
fn moved_tabs_keep_their_index_entries_and_unloaded_content() {
    use crate::app::services::session_store::cold_tab_from_workspace_tab;
    let root = tempfile::tempdir().unwrap();
    let tabs: Vec<_> = (0..7)
        .map(|i| disk_tab(&write_file(root.path(), &format!("{i}"), "text"), "text"))
        .collect();
    let names = |manager: &TabManager| -> Vec<(String, Option<String>)> {
        let tabs = manager.tabs.iter().enumerate();
        tabs.map(|(index, tab)| {
            let unloaded = manager.cold_session_tabs().get(&index);
            (
                tab.active_buffer().name.clone(),
                unloaded.map(|cold| cold.buffers[0].name.clone()),
            )
        })
        .collect()
    };
    let assert_indexed = |manager: &TabManager| {
        let mut rebuilt = manager.clone();
        rebuilt.rebuild_buffer_tab_index();
        assert_eq!(manager.buffer_tab_index, rebuilt.buffer_tab_index);
        assert_eq!(manager.path_tab_index, rebuilt.path_tab_index);
        for (name, unloaded) in names(manager) {
            let expected = (name.parse::<u8>().unwrap() >= 2).then_some(name);
            assert_eq!(unloaded, expected);
        }
    };
    let mut manager = TabManager::new();
    manager.set_tabs(tabs, 0);
    for index in 2..7 {
        let cold = cold_tab_from_workspace_tab(&manager.tabs[index]);
        manager.set_cold_session_tab(index, cold);
    }
    for (leaving, to) in [(&[0][..], 6), (&[1, 3, 6], 0), (&[0, 1, 2], 2), (&[], 3)] {
        let moved = manager.remove_tabs(leaving);
        assert_eq!(moved.len(), leaving.len());
        assert_eq!(manager.tabs.len(), 7 - leaving.len());
        assert_indexed(&manager);
        manager.insert_tabs(to, moved);
        assert_eq!(manager.tabs.len(), 7);
        assert_indexed(&manager);
    }
}

/// Closing many tabs at once ends where closing them one after another did,
/// in whatever order: the same tabs, active tab, indexes and unloaded content.
#[test]
fn closing_tabs_together_is_closing_them_one_by_one() {
    use crate::app::services::session_store::cold_tab_from_workspace_tab;
    const TABS: usize = 6;
    let names = |manager: &TabManager| -> Vec<String> {
        let tabs = manager.tabs.iter();
        tabs.map(|tab| tab.active_buffer().name.clone()).collect()
    };
    let mut full = TabManager::for_test_tabs((0..TABS).map(|i| tab(&i.to_string())).collect());
    for index in [1, 3, 4] {
        let unloaded = cold_tab_from_workspace_tab(&full.tabs[index]);
        full.set_cold_session_tab(index, unloaded);
    }
    let mut random = crate::app::app_state::test_support::Lcg(25);
    for chosen in 0..1_usize << TABS {
        let mut closing: Vec<_> = (0..TABS).filter(|index| chosen >> index & 1 == 1).collect();
        for at in (1..closing.len()).rev() {
            closing.swap(at, random.below(at + 1));
        }
        for active in 0..TABS {
            let mut together = full.clone();
            together.active_tab_index = active;
            let mut left = names(&full);
            let mut expected = active;
            for name in closing.iter().map(ToString::to_string) {
                let index = left.iter().position(|other| *other == name).unwrap();
                left.remove(index);
                expected -= usize::from(expected > index);
                expected = expected.min(left.len().saturating_sub(1));
            }
            together.close_tabs(&closing);
            let case = format!("{closing:?} of {TABS}, {active} active");
            assert_eq!(names(&together), left, "{case}");
            assert_eq!(together.active_tab_index, expected, "{case}");
            let mut rebuilt = together.clone();
            rebuilt.rebuild_buffer_tab_index();
            assert_eq!(together.buffer_tab_index, rebuilt.buffer_tab_index);
            for (index, name) in left.iter().enumerate() {
                let unloaded = together.cold_session_tabs().get(&index);
                let unloaded = unloaded.map(|unloaded| unloaded.buffers[0].name.as_str());
                let expected = ["1", "3", "4"].contains(&name.as_str());
                assert_eq!(unloaded, expected.then_some(name.as_str()), "{case}");
            }
        }
    }
}

/// Lookups by id trust the index only as far as the tab it names, so they are
/// right while `tabs` has changed without it, and a closed buffer is not found.
#[test]
fn buffers_are_found_by_id_while_the_index_is_behind() {
    let find = |manager: &mut TabManager, id: BufferId| {
        let found = manager.buffer_location(id).map(|(index, _)| index);
        let read = manager.buffer_by_id(id).map(|buffer| buffer.id);
        assert_eq!(read, found.map(|_| id));
        let written = manager.buffer_by_id_mut(id).map(|buffer| buffer.id);
        assert_eq!(written, read);
        found
    };
    let mut manager = TabManager::for_test_tabs(vec![tab("a"), tab("b"), tab("c")]);
    let ids: Vec<_> = manager
        .tabs
        .iter()
        .map(|tab| tab.active_buffer().id)
        .collect();
    let _ = super::TABS_LOOKED_AT.take();
    assert_eq!(find(&mut manager, ids[2]), Some(2));
    assert_eq!(super::TABS_LOOKED_AT.take(), 3, "one tab a lookup");
    // Stale: every entry names a tab that holds another buffer, or none.
    manager.tabs.rotate_left(1);
    for (id, index) in [(ids[0], 2), (ids[1], 0), (ids[2], 1)] {
        assert_eq!(find(&mut manager, id), Some(index));
    }
    manager.tabs.truncate(1);
    assert_eq!(find(&mut manager, ids[0]), None);
    assert_eq!(find(&mut manager, ids[1]), Some(0));
    // Missing: a tab the index has never seen.
    let unseen = tab("d");
    let unseen_id = unseen.active_buffer().id;
    manager.tabs.push(unseen);
    assert_eq!(find(&mut manager, unseen_id), Some(1));
}

/// `path_owner` and the lookups of a sweep agree, for every name.
fn owner_of(
    manager: &TabManager,
    open_files: &mut super::OpenFileAliases,
    path: &std::path::Path,
) -> Option<usize> {
    use crate::app::path_identity::alias_index::ObservedPath;
    let found = manager.path_owner_among(open_files, &ObservedPath::new(path));
    let alone = manager.find_tab_by_path(path);
    assert_eq!(found.map(|(_, tab, view)| (tab, view)), alone, "{path:?}");
    let owner = found.map(|(buffer, tab, _)| (manager.tabs[tab].buffer_by_id(buffer), tab));
    owner.map(|(buffer, tab)| {
        assert!(buffer.is_some(), "{path:?}");
        tab
    })
}

/// Files opened, closed and moved to other tabs while a sweep runs are found
/// by their other names, although the open files were looked at only once.
#[test]
fn a_sweep_follows_the_tabs_it_opens_and_closes() {
    use super::OpenFileAliases;
    use crate::app::path_identity::alias_index::ObservedPath;
    use crate::app::path_identity::probe_counts;
    let root = tempfile::tempdir().unwrap();
    let names = ["a", "b", "c", "d"].map(|name| {
        let path = write_file(root.path(), name, name);
        let link = root.path().join(format!("{name}_link"));
        std::fs::hard_link(&path, &link).unwrap();
        (path, link)
    });
    let mut manager = TabManager::new();
    manager.set_tabs(vec![disk_tab(&names[0].0, "a"), tab("other")], 0);
    let mut open_files = OpenFileAliases::default();
    assert_eq!(owner_of(&manager, &mut open_files, &names[0].1), Some(0));
    for (index, (path, link)) in names.iter().enumerate().skip(1) {
        assert_eq!(owner_of(&manager, &mut open_files, link), None);
        let opened = disk_tab(path, "text");
        let _ = probe_counts::take();
        let files = open_files.arriving(&manager, &opened, &[ObservedPath::new(path)]);
        manager.insert_tab(0, opened);
        open_files.installed(&manager, files);
        assert_eq!(probe_counts::take().observed, 1, "only the new file");
        assert_eq!(owner_of(&manager, &mut open_files, link), Some(0));
        assert_eq!(
            owner_of(&manager, &mut open_files, &names[0].1),
            Some(index)
        );
    }
    // Tabs are d, c, b, a, other. Without notice of the change, the next
    // lookup looks at every open file again.
    manager.close_tab_internal(1);
    assert_eq!(owner_of(&manager, &mut open_files, &names[2].1), None);
    assert_eq!(owner_of(&manager, &mut open_files, &names[1].1), Some(1));
    assert!(manager.reorder_tab(0, 2));
    assert_eq!(owner_of(&manager, &mut open_files, &names[3].1), Some(2));
}

#[cfg(unix)]
#[test]
fn a_retargeted_parent_directory_changes_the_owner() {
    use super::OpenFileAliases;
    let root = tempfile::tempdir().unwrap();
    let [a, b] = ["a", "b"].map(|name| {
        let directory = root.path().join(name);
        std::fs::create_dir(&directory).unwrap();
        write_file(&directory, "file", name)
    });
    let current = root.path().join("current");
    std::os::unix::fs::symlink(root.path().join("a"), &current).unwrap();
    let mut manager = TabManager::new();
    manager.set_tabs(vec![tab("other"), disk_tab(&current.join("file"), "a")], 0);
    assert_eq!(
        owner_of(&manager, &mut OpenFileAliases::default(), &a),
        Some(1)
    );
    assert_eq!(
        owner_of(&manager, &mut OpenFileAliases::default(), &b),
        None
    );
    std::fs::remove_file(&current).unwrap();
    std::os::unix::fs::symlink(root.path().join("b"), &current).unwrap();
    assert_eq!(
        owner_of(&manager, &mut OpenFileAliases::default(), &a),
        None
    );
    assert_eq!(
        owner_of(&manager, &mut OpenFileAliases::default(), &b),
        Some(1)
    );
}
