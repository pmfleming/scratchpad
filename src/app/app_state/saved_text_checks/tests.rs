//! Whether a file counts as changed after its edits are undone, redone,
//! forgotten or overtaken by a save, for a short text (compared at once) and
//! a long one (compared on the analysis lane, which the tests hold).
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::{
    disk_buffer, test_app_with_tabs, wait_for_background_io, write_file,
};
use crate::app::app_state::workspace::{editing, mutation};
use crate::app::domain::{BufferState, CharCursor, CursorRange, WorkspaceTab};
use crate::app::services::background_io::{BackgroundIoRequest, serve_analysis_request_for_test};
use crate::app::services::file_controller::FileController;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

struct Fixture {
    path: PathBuf,
    app: ScratchpadApp,
    lane: Receiver<BackgroundIoRequest>,
    _root: tempfile::TempDir,
}

impl Fixture {
    /// A saved file of `lines` lines, shown in the only tab.
    fn new(lines: usize) -> Self {
        let root = tempfile::tempdir().unwrap();
        let text = "0123456789 abcdef\n".repeat(lines);
        let path = write_file(root.path(), "file.txt", &text);
        let tab = WorkspaceTab::new(disk_buffer(&path, &text));
        let mut app = test_app_with_tabs(root.path(), vec![tab]);
        let lane = app.state.background_io.tx.hold_analysis_lane_for_test();
        Self {
            path,
            app,
            lane,
            _root: root,
        }
    }

    fn short_and_long() -> [Self; 2] {
        [Self::new(10), Self::new(20_000)]
    }

    fn buffer(&mut self) -> &mut BufferState {
        let tab = self.app.tab_manager.active_tab_mut().unwrap();
        tab.active_buffer_mut()
    }

    fn is_dirty(&mut self) -> bool {
        self.buffer().is_dirty
    }

    /// Replaces `range` as one edit of its own.
    fn edit(&mut self, range: Range<usize>, text: &str) {
        let caret = CursorRange::one(CharCursor::new(range.start));
        let buffer = self.buffer();
        buffer.document_mut().seal_history_group();
        buffer
            .replace_char_ranges_with_undo(&[(range, text.to_owned())], caret, caret)
            .unwrap();
        mutation::finalize_active_buffer_text_mutation(&mut self.app, 0);
    }

    fn undo(&mut self) {
        assert!(editing::undo_active_buffer_text_operation(&mut self.app));
    }

    fn redo(&mut self) {
        assert!(editing::redo_active_buffer_text_operation(&mut self.app));
    }

    /// Serves what waits on the lane; how many comparisons read the text.
    fn serve(&mut self) -> usize {
        let mut read = 0;
        while let Ok(request) = self.lane.try_recv() {
            let comparison = matches!(request, BackgroundIoRequest::CompareSavedText { .. });
            let result = serve_analysis_request_for_test(request).unwrap();
            if comparison {
                use crate::app::services::background_io::BackgroundIoResult as Result;
                read += usize::from(matches!(
                    result,
                    Result::SavedTextCompared { same: Some(_), .. }
                ));
            }
            self.app.apply_background_io_result(result);
        }
        read
    }
}

#[test]
fn undoing_to_the_saved_text_of_a_long_file_clears_its_mark_after_a_comparison() {
    let mut f = Fixture::new(20_000);
    f.edit(4..4, "x");
    f.undo();
    assert!(f.is_dirty(), "changed until the texts are compared");
    f.app.tab_manager.clear_session_dirty();
    assert_eq!(f.serve(), 1);
    assert!(!f.is_dirty());
    assert!(f.app.tab_manager.session_dirty, "the mark is saved too");
    f.redo();
    assert!(f.is_dirty());
    assert_eq!(f.serve(), 0, "another length needs no comparison");
}

#[test]
fn a_short_file_is_compared_at_once() {
    let mut f = Fixture::new(10);
    f.edit(4..4, "x");
    f.undo();
    assert!(!f.is_dirty());
    f.redo();
    assert!(f.is_dirty());
    assert_eq!(f.serve(), 0);
}

#[test]
fn another_text_of_the_saved_length_stays_changed() {
    for mut f in Fixture::short_and_long() {
        f.edit(4..5, "x");
        f.edit(6..7, "y");
        f.undo();
        f.serve();
        assert!(f.is_dirty(), "one edit is left");
        f.undo();
        f.serve();
        assert!(!f.is_dirty());
    }
}

/// Forgetting the history numbers its entries from the start again, so an
/// entry says nothing about the text that was saved.
#[test]
fn the_length_and_place_in_a_forgotten_history_do_not_make_a_text_the_saved_one() {
    for mut f in Fixture::short_and_long() {
        let id = f.buffer().id;
        f.edit(4..5, "x");
        assert!(mutation::clear_text_history(&mut f.app, &[id]));
        f.edit(6..7, "y");
        f.undo();
        f.serve();
        assert!(f.is_dirty(), "the forgotten edit is still in the text");
        f.edit(4..5, "4");
        f.edit(0..0, "z");
        f.undo();
        f.serve();
        assert!(!f.is_dirty(), "undone to the saved text, typed again");
    }
}

#[test]
fn a_comparison_the_text_has_left_behind_is_stopped_and_not_the_answer() {
    let mut f = Fixture::new(20_000);
    f.edit(4..5, "x");
    f.undo();
    f.edit(4..5, "y");
    assert_eq!(f.serve(), 0, "stopped before it read");
    assert!(f.is_dirty());
    f.undo();
    for _ in 0..5 {
        f.redo();
        f.undo();
    }
    assert_eq!(f.lane.try_iter().count(), 1, "one at a time");
}

#[test]
fn an_answer_for_another_path_or_saved_text_is_not_applied() {
    let mut f = Fixture::new(20_000);
    f.edit(4..5, "x");
    f.undo();
    f.buffer().set_path(None);
    let request = f.lane.try_recv().unwrap();
    let result = serve_analysis_request_for_test(request).unwrap();
    f.app.apply_background_io_result(result);
    assert!(f.is_dirty(), "asked for the path it had");
    assert_eq!(f.serve(), 1, "asked again for the path it has");
    assert!(!f.is_dirty());

    f.edit(4..5, "x");
    f.undo();
    let other = crate::app::domain::TextDocument::new("0".repeat(360_000)).snapshot();
    let other = crate::app::domain::buffer::SavedText::of(&other).unwrap();
    f.buffer().set_saved_text(Some(other));
    f.serve();
    assert!(f.is_dirty(), "asked about a text that is saved no more");
}

/// Undoing while a save is written holds the text against the old file; the
/// file has the edit when the save is done.
#[test]
fn a_text_undone_or_redone_during_a_save_is_held_against_what_was_written() {
    for lines in [10, 20_000] {
        for redo in [false, true] {
            let mut f = Fixture::new(lines);
            f.edit(4..5, "x");
            let id = f.buffer().id;
            assert!(FileController::save_file_at(&mut f.app, 0));
            f.undo();
            f.serve();
            assert!(!f.is_dirty(), "the old file has this text");
            if redo {
                f.redo();
                f.serve();
                assert!(f.is_dirty());
            }
            while f.app.state.background_io.has_pending_save_for_buffer(id) {
                f.app.drain_background_io_results();
                std::thread::yield_now();
            }
            f.serve();
            let written = std::fs::read_to_string(&f.path).unwrap();
            assert_eq!(f.buffer().text() == written, redo);
            assert_eq!(f.is_dirty(), !redo, "lines={lines}");
            wait_for_background_io(&mut f.app);
        }
    }
}

#[test]
fn a_jump_in_the_history_of_a_long_file_finds_the_saved_text() {
    let mut f = Fixture::new(20_000);
    let id = f.buffer().id;
    let saved = f.buffer().document().history_now();
    f.edit(4..5, "x");
    f.edit(8..9, "y");
    assert!(mutation::navigate_text_history(
        &mut f.app, id, saved, false
    ));
    f.app.queue_text_preparations();
    while f.buffer().is_preparing_text() {
        f.app.drain_background_io_results();
        std::thread::yield_now();
    }
    assert!(f.is_dirty());
    assert_eq!(f.serve(), 1);
    assert!(!f.is_dirty());
}

#[test]
fn a_restored_document_with_unsaved_edits_can_be_undone_to_the_saved_text() {
    for mut f in Fixture::short_and_long() {
        f.edit(4..4, "x");
        let digest = f.buffer().saved_digest().map(str::to_owned);
        f.buffer().restore_saved_digest(digest);
        f.undo();
        f.serve();
        assert!(!f.is_dirty());
        f.redo();
        assert!(f.is_dirty());
        assert_eq!(f.serve(), 0, "the comparison found the saved length");
    }
}

#[test]
fn an_unreadable_text_counts_as_changed_and_is_asked_about_once() {
    let mut f = Fixture::new(20_000);
    f.edit(4..5, "x");
    f.undo();
    f.buffer()
        .document()
        .piece_tree()
        .inject_read_failure_for_test();
    f.serve();
    assert!(f.is_dirty());
    f.app.maintain_saved_text_checks();
    assert_eq!(f.serve(), 0);
}

#[test]
fn a_comparison_that_found_no_room_is_sent_with_a_later_frame() {
    let mut f = Fixture::new(20_000);
    f.edit(4..5, "x");
    // Nothing takes the requests of this lane, and it holds none.
    drop(std::mem::replace(&mut f.lane, std::sync::mpsc::channel().1));
    f.undo();
    assert!(f.app.state.background_io.saved_text_checks.is_empty());
    assert!(f.is_dirty());
    f.lane = f.app.state.background_io.tx.hold_analysis_lane_for_test();
    f.app.maintain_saved_text_checks();
    assert_eq!(f.serve(), 1);
    assert!(!f.is_dirty());
}
