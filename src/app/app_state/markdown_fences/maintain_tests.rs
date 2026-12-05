//! The per-frame upkeep of the fence indexes visits only the documents
//! that need it: one with edits made outside its editor, one that closed
//! or switched Markdown off, one whose scan the lane could not take. Idle
//! documents with Markdown on cost nothing per frame.
use super::take_buffer_lookups;
use super::tests::{assert_matches, held_lane, markdown, metrics_guard, pump_until, status, turn};
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::test_app_with_tabs;
use crate::app::domain::markdown::FenceIndexStatus;
use crate::app::domain::{BufferId, BufferState, CursorRange, WorkspaceTab};

/// An app with `count` tabs of Markdown text.
fn app_with_tabs(root: &std::path::Path, count: usize) -> (ScratchpadApp, Vec<BufferId>) {
    let buffers: Vec<_> = (0..count)
        .map(|index| BufferState::new(format!("{index}.md"), markdown(400), None))
        .collect();
    let ids = buffers.iter().map(|buffer| buffer.id).collect();
    let tabs = buffers.into_iter().map(WorkspaceTab::new).collect();
    (test_app_with_tabs(root, tabs), ids)
}

fn buffer_mut(app: &mut ScratchpadApp, id: BufferId) -> &mut BufferState {
    app.tab_manager
        .tabs
        .as_mut_slice()
        .iter_mut()
        .find_map(|tab| tab.buffer_by_id_mut(id))
        .unwrap()
}

fn all_complete(app: &ScratchpadApp, ids: &[BufferId]) -> bool {
    ids.iter()
        .all(|&id| status(app, id) == Some(FenceIndexStatus::Complete))
}

#[test]
fn idle_documents_cost_nothing_per_frame() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let (mut app, ids) = app_with_tabs(root.path(), 40);
    for &id in &ids {
        app.set_buffer_markdown(id, true);
    }
    assert!(frames_until_complete(&mut app, &ids));
    app.drain_background_io_results();
    app.maintain_markdown_fence_indexes();
    take_buffer_lookups();
    for _ in 0..3 {
        app.maintain_markdown_fence_indexes();
    }
    assert_eq!(take_buffer_lookups(), 0, "idle documents were visited");

    // An edit made outside the editor: that document alone is visited, and
    // its index catches up.
    let edited = ids[7];
    let caret = CursorRange::default();
    buffer_mut(&mut app, edited)
        .replace_char_ranges_with_undo(&[(0..0, "```\n".into())], caret, caret)
        .unwrap();
    app.maintain_markdown_fence_indexes();
    assert_eq!(take_buffer_lookups(), 1);
    assert!(pump_until(&mut app, |app| status(app, edited)
        == Some(FenceIndexStatus::Complete)));
    let text = buffer_mut(&mut app, edited).text();
    assert_matches(&app, edited, &text);
}

/// Markdown switched off by a flag write alone (no `set_buffer_markdown`):
/// the document's next edit reports it, and that frame drops its index and
/// its log.
#[test]
fn a_document_that_switched_off_is_dropped_at_its_next_edit() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let (mut app, ids) = app_with_tabs(root.path(), 2);
    let id = ids[0];
    app.set_buffer_markdown(id, true);
    assert!(pump_until(&mut app, |app| status(app, id)
        == Some(FenceIndexStatus::Complete)));
    buffer_mut(&mut app, id).markdown = false;
    let caret = CursorRange::default();
    buffer_mut(&mut app, id)
        .replace_char_ranges_with_undo(&[(0..0, "x".into())], caret, caret)
        .unwrap();
    app.maintain_markdown_fence_indexes();
    assert!(app.markdown_fence_index(id).is_none());
    assert!(!buffer_mut(&mut app, id).document().has_fence_edit_log());
}

/// More scans than the analysis lane's queue holds: those it refused stay
/// pending and later frames queue them, with no edit to prompt them.
#[test]
fn scans_the_lane_refused_are_queued_on_later_frames() {
    let _guard = metrics_guard();
    let root = tempfile::tempdir().unwrap();
    let (mut app, ids) = app_with_tabs(root.path(), 24);
    let mut lane = held_lane(&mut app);
    for &id in &ids {
        app.set_buffer_markdown(id, true);
    }
    assert!(
        ids.iter()
            .any(|&id| status(&app, id) == Some(FenceIndexStatus::Pending)),
        "the queue was full"
    );
    for _ in 0..10_000 {
        if all_complete(&app, &ids) {
            break;
        }
        turn(&mut app, &mut lane);
        app.maintain_markdown_fence_indexes();
    }
    assert!(all_complete(&app, &ids));
    assert_eq!(lane.scans(), 0);
}

/// Frames until every index is complete: results applied, then upkeep.
fn frames_until_complete(app: &mut ScratchpadApp, ids: &[BufferId]) -> bool {
    pump_until(app, |_| true);
    for _ in 0..60_000 {
        if all_complete(app, ids) {
            return true;
        }
        app.drain_background_io_results();
        app.maintain_markdown_fence_indexes();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    false
}
