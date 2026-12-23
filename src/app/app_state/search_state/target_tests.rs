use super::{collect_search_targets_in_tab, file_identity_for_buffer, take_target_snapshots};
use crate::app::app_state::search_state::runtime::collect_search_targets;
use crate::app::app_state::{ScratchpadApp, SearchScope};
use crate::app::domain::{BufferId, BufferState, SplitAxis, WorkspaceTab, tab::take_view_lookups};
use std::path::PathBuf;

const SHARED_VIEWS: usize = 1_000;

fn untitled(name: &str) -> BufferState {
    BufferState::new(name.to_owned(), "plan".to_owned(), None)
}

fn saved(path: &str) -> BufferState {
    let mut buffer = untitled(path);
    // As a restored session can have it: two buffers of one path in a tab.
    buffer.set_path(Some(PathBuf::from(path)));
    buffer
}

/// Opens `buffer` in a split before or after the active view.
fn split_open(tab: &mut WorkspaceTab, buffer: BufferState, before: bool) {
    let opened = tab.open_buffer_as_split(buffer, SplitAxis::Vertical, before, 0.5);
    assert!(opened.is_some());
}

/// What was collected before, view by view: the file, buffer and view of each
/// target in order.
fn collected_view_by_view(
    tab: &WorkspaceTab,
    prioritized: Option<BufferId>,
) -> Vec<(BufferId, u64)> {
    let views = tab.layout.views();
    let ids = tab.ordered_view_ids_in_layout_order();
    let in_layout = ids.iter().filter_map(|id| tab.layout.view(*id));
    let mut targets = Vec::new();
    for view in in_layout.chain(views) {
        let file = file_identity_for_buffer(tab.buffer_by_id(view.buffer_id).unwrap());
        if !targets.iter().any(|(seen, _)| *seen == file) {
            targets.push((file, (view.buffer_id, view.id)));
        }
    }
    let mut files = Vec::new();
    for view in views {
        let file = file_identity_for_buffer(tab.buffer_by_id(view.buffer_id).unwrap());
        if !files.contains(&file) {
            files.push(file);
        }
    }
    let first = prioritized
        .and_then(|id| tab.buffer_by_id(id))
        .map(file_identity_for_buffer)
        .and_then(|file| files.iter().position(|other| *other == file));
    files.rotate_left(first.unwrap_or(0));
    files
        .iter()
        .map(|file| targets.iter().find(|(other, _)| other == file).unwrap().1)
        .collect()
}

fn assert_same_targets(tab: &WorkspaceTab, case: &str) {
    let buffers = tab.buffers().map(|buffer| Some(buffer.id));
    for prioritized in buffers.chain([None, Some(BufferId::MAX)]) {
        let targets: Vec<_> = collect_search_targets_in_tab(3, tab, "label", prioritized)
            .into_iter()
            .map(|target| {
                assert_eq!((target.tab_index, target.tab_label.as_str()), (3, "label"));
                (target.buffer_id, target.view_id)
            })
            .collect();
        let expected = collected_view_by_view(tab, prioritized);
        assert_eq!(targets, expected, "{case}, first {prioritized:?}");
    }
}

#[test]
fn targets_keep_the_views_the_order_and_the_first_file_they_had() {
    let mut tab = WorkspaceTab::new(untitled("one"));
    assert_same_targets(&tab, "one view");
    for before in [false, true, true] {
        let axis = SplitAxis::Horizontal;
        let split = tab.split_active_view_with_placement(axis, before, 0.5);
        assert!(split.is_some());
    }
    assert_same_targets(&tab, "one buffer in four views");
    for index in 0..6 {
        split_open(&mut tab, untitled("other"), index % 2 == 0);
        assert!(tab.split_active_view(SplitAxis::Vertical).is_some());
    }
    assert_same_targets(&tab, "seven buffers in sixteen views");
    // Listed first and laid out last, and the other way round.
    split_open(&mut tab, saved("shared.md"), false);
    split_open(&mut tab, saved("shared.md"), true);
    split_open(&mut tab, saved("own.md"), true);
    split_open(&mut tab, saved("shared.md"), false);
    assert_same_targets(&tab, "several buffers of one path");
    let targets = collect_search_targets_in_tab(0, &tab, "tab", None);
    assert_eq!(targets.len(), 9, "seven untitled and two paths");
}

fn app_with(root: &std::path::Path, tab: WorkspaceTab) -> ScratchpadApp {
    let mut app = crate::app::app_state::test_support::test_app(root);
    app.set_session_persist_on_drop(false);
    app.tab_manager.set_tabs(vec![tab], 0);
    app
}

#[test]
fn collecting_targets_costs_one_document_per_file_and_no_look_at_each_view() {
    let root = tempfile::tempdir().unwrap();
    let mut shared = WorkspaceTab::new(untitled("shared"));
    while shared.layout.views().len() < SHARED_VIEWS {
        assert!(shared.split_active_view(SplitAxis::Vertical).is_some());
    }
    let mut distinct = WorkspaceTab::new(untitled("first"));
    while distinct.layout.views().len() < 200 {
        split_open(&mut distinct, untitled("another"), false);
    }
    for (tab, files) in [(shared, 1), (distinct, 200)] {
        let app = app_with(root.path(), tab);
        for scope in [SearchScope::ActiveWorkspaceTab, SearchScope::AllOpenTabs] {
            let _ = (take_target_snapshots(), take_view_lookups());
            assert_eq!(collect_search_targets(&app, scope).len(), files);
            assert_eq!(take_target_snapshots(), files, "{scope:?}");
            // The active view, for the file to search first.
            assert!(take_view_lookups() <= 1, "{scope:?}");
        }
    }
}
