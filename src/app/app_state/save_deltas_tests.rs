//! A shown file's marks through its life: edits, undo and redo, saves that
//! race edits, a restored dirty buffer, the disk changing under it, and the
//! setting. Comparisons run on a held analysis lane, one turn each, and the
//! frames' clock is moved past the settling time instead of waited for.
use super::{LineChanges, SETTLE};
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::{
    disk_buffer, test_app_with_tabs, wait_for_background_io,
};
use crate::app::domain::{BufferFreshness, BufferState, CharCursor, CursorRange, WorkspaceTab};
use crate::app::services::background_io::AnalysisLaneForTest;
use crate::app::services::file_controller::FileController;
use std::path::PathBuf;
use std::time::Instant;

struct Fixture {
    _directory: tempfile::TempDir,
    path: PathBuf,
    app: ScratchpadApp,
    lane: AnalysisLaneForTest,
}

impl Fixture {
    /// A clean buffer of a file holding `text`, shown in the active tab.
    fn new(text: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("file.txt");
        std::fs::write(&path, text).unwrap();
        Self::with_buffer(directory, path.clone(), disk_buffer(&path, text))
    }

    fn with_buffer(directory: tempfile::TempDir, path: PathBuf, buffer: BufferState) -> Self {
        let app = test_app_with_tabs(directory.path(), vec![WorkspaceTab::new(buffer)]);
        Self::with_app(directory, path, app)
    }

    fn with_app(directory: tempfile::TempDir, path: PathBuf, mut app: ScratchpadApp) -> Self {
        let lane =
            AnalysisLaneForTest::new(app.state.background_io.tx.hold_analysis_lane_for_test());
        Self {
            _directory: directory,
            path,
            app,
            lane,
        }
    }

    fn buffer(&mut self) -> &mut BufferState {
        self.app
            .tab_manager
            .active_tab_mut()
            .unwrap()
            .active_buffer_mut()
    }

    /// A frame, and one after the text rested: what they send waits.
    fn send(&mut self) {
        let now = Instant::now();
        self.app.visit_save_deltas(now);
        self.app.visit_save_deltas(now + SETTLE);
    }

    /// [`Self::send`], then the comparison sent, if any.
    fn frame(&mut self) {
        self.send();
        for result in self.lane.turn() {
            self.app.apply_background_io_result(result);
        }
    }

    fn runs(&mut self) -> Option<Vec<(usize, usize)>> {
        let runs = self.buffer().document().save_delta_runs()?;
        Some(runs.iter().map(|run| (run.start, run.len)).collect())
    }

    fn shown(&mut self) -> Option<(Vec<(usize, usize)>, LineChanges)> {
        let buffer = self.app.tab_manager.active_tab().unwrap().active_buffer();
        let (runs, kind) = self.app.state.background_io.save_deltas.changes(buffer)?;
        Some((runs.iter().map(|run| (run.start, run.len)).collect(), kind))
    }

    /// Replaces `range` with `text` as typing does.
    fn edit(&mut self, range: std::ops::Range<usize>, text: &str) {
        let cursor = CursorRange::one(CharCursor::new(range.start));
        let buffer = self.buffer();
        buffer
            .document_mut()
            .replace_char_ranges_with_undo(&[(range, text.to_owned())], cursor, cursor)
            .unwrap();
        buffer.document_mut().seal_history_group();
        buffer.mark_dirty_after_local_edit();
    }

    fn undo(&mut self) {
        let buffer = self.buffer();
        buffer.undo_last_text_operation().unwrap();
        buffer.mark_dirty_after_local_edit();
    }

    fn save(&mut self) {
        assert!(FileController::save_file_at(&mut self.app, 0));
    }
}

#[test]
fn a_clean_file_starts_unmarked_and_typing_marks_its_line() {
    let mut f = Fixture::new("a\nb\nc");
    f.frame();
    assert_eq!(f.runs(), Some(vec![]), "known, nothing marked");
    f.edit(2..2, "x");
    f.frame();
    assert_eq!(f.shown(), Some((vec![(1, 1)], LineChanges::Unsaved)));
}

#[test]
fn undo_to_the_saved_text_clears_and_past_it_marks_the_line_exactly() {
    let mut f = Fixture::new("a\nb\nc");
    f.frame();
    f.edit(2..3, "B");
    f.undo();
    f.frame();
    assert_eq!(f.runs(), Some(vec![]), "undone to the saved text");
    f.edit(2..3, "B");
    f.save();
    wait_for_background_io(&mut f.app);
    f.frame();
    assert_eq!(f.runs(), Some(vec![]), "saved");
    f.edit(0..0, "x\n");
    f.undo();
    f.undo();
    f.frame();
    assert_eq!(
        f.runs(),
        Some(vec![(1, 1)]),
        "past the save: the line differs"
    );
}

#[test]
fn a_save_raced_by_an_edit_keeps_only_the_later_edit_marked() {
    let mut f = Fixture::new("a\nb\nc");
    f.frame();
    f.edit(0..1, "A");
    f.save();
    f.edit(4..5, "C");
    wait_for_background_io(&mut f.app);
    assert!(f.buffer().is_dirty, "the save was for the earlier text");
    f.frame();
    assert_eq!(f.runs(), Some(vec![(2, 1)]), "only the edit after the save");
}

#[test]
fn a_comparison_for_an_older_revision_is_dropped() {
    let mut f = Fixture::new("a\nb\nc");
    f.frame();
    f.edit(2..3, "B");
    f.edit(0..0, "x\n");
    f.undo();
    f.send();
    f.edit(4..4, "y");
    for result in f.lane.turn() {
        f.app.apply_background_io_result(result);
    }
    let tracked = Some(vec![(0, 0), (1, 2)]);
    assert_eq!(f.runs(), tracked, "the tracker's runs stay");
    f.frame();
    assert_eq!(
        f.runs(),
        Some(vec![(1, 2)]),
        "compared again for the new text"
    );
}

#[test]
fn untitled_buffers_and_the_setting_off_track_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let untitled = BufferState::new("untitled".into(), "a".into(), None);
    let mut f = Fixture::with_buffer(directory, PathBuf::new(), untitled);
    f.frame();
    assert!(!f.buffer().document().has_save_delta(), "never saved");

    let mut f = Fixture::new("a\nb");
    f.frame();
    crate::app::app_state::settings_controller::set_show_unsaved_changes(&mut f.app, false);
    f.edit(0..0, "x");
    f.send();
    assert!(!f.buffer().document().has_save_delta(), "off: no tracker");
    assert_eq!(f.lane.turn().len(), 0, "off: nothing compared");
    crate::app::app_state::settings_controller::set_show_unsaved_changes(&mut f.app, true);
    f.frame();
    assert_eq!(
        f.runs(),
        Some(vec![(0, 1)]),
        "on: the shown dirty buffer is compared"
    );
}

#[test]
fn a_restored_dirty_buffer_is_compared_when_first_shown() {
    let mut f = Fixture::new("a\nb\nc");
    let buffer = f.buffer();
    buffer.document_mut().replace_text("a\nB\nc".into());
    buffer.is_dirty = true;
    f.app.visit_save_deltas(Instant::now());
    assert_eq!(f.runs(), None, "unknown until compared");
    f.frame();
    assert_eq!(f.runs(), Some(vec![(1, 1)]));
}

#[test]
fn unsaved_edits_are_compared_with_the_disk_file_that_changed_under_them() {
    let mut f = Fixture::new("a\nb\nc");
    f.frame();
    f.edit(0..1, "A");
    f.frame();
    std::fs::write(&f.path, "a\nb\nC").unwrap();
    FileController::refresh_active_buffer_disk_state(&mut f.app);
    wait_for_background_io(&mut f.app);
    assert_eq!(f.buffer().freshness, BufferFreshness::ConflictOnDisk);
    f.frame();
    assert_eq!(
        f.shown(),
        Some((vec![(0, 1), (2, 1)], LineChanges::DiskChanged)),
        "what saving would overwrite"
    );
}

#[test]
fn a_file_above_the_comparison_limit_keeps_the_trackers_runs() {
    let line = "x".repeat(1023) + "\n";
    let text = line.repeat(33 * 1024);
    let mut f = Fixture::new(&text);
    f.frame();
    f.edit(0..1, "z");
    f.edit(0..0, "y\n");
    f.undo();
    f.send();
    assert_eq!(f.lane.turn().len(), 0, "no comparison is queued");
    assert_eq!(
        f.runs(),
        Some(vec![(0, 1)]),
        "not compared: the tracker's runs"
    );
    f.send();
    assert_eq!(f.lane.turn().len(), 0, "and none on the next frames");
}

#[test]
fn an_automatic_reload_shows_the_lines_it_changed_until_the_next_edit() {
    let mut f = Fixture::new("a\nb\nc\nd");
    f.frame();
    std::fs::write(&f.path, "a\nB\nc\nd\ne").unwrap();
    FileController::refresh_active_buffer_disk_state(&mut f.app);
    wait_for_background_io(&mut f.app);
    assert_eq!(f.buffer().freshness, BufferFreshness::AutoReloaded);
    f.frame();
    assert_eq!(
        f.shown(),
        Some((vec![(1, 1), (4, 1)], LineChanges::Reloaded)),
        "the lines the disk change touched"
    );
    f.edit(0..0, "x");
    f.frame();
    assert_eq!(
        f.shown(),
        Some((vec![(0, 1)], LineChanges::Unsaved)),
        "after an edit: only the edit"
    );
}

#[test]
fn a_line_typed_in_front_of_another_and_split_off_marks_only_itself() {
    let mut f = Fixture::new("a\nb\nc\nd");
    f.frame();
    f.edit(2..2, "X");
    f.edit(3..3, "\n");
    assert_eq!(f.runs(), Some(vec![(1, 2)]), "the tracker: both lines");
    f.frame();
    assert_eq!(f.runs(), Some(vec![(1, 1)]), "compared: only the new line");
    f.edit(6..8, "");
    f.frame();
    assert_eq!(
        f.runs(),
        Some(vec![(1, 1), (3, 0)]),
        "a deletion beside it keeps its mark"
    );
}

#[path = "save_deltas_lifecycle_tests.rs"]
mod lifecycle;
