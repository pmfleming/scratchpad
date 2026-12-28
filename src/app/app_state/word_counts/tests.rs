//! The word count from the text to the status bar, with the analysis lane
//! held by the test.
use super::{MAX_BYTES, PAUSE};
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::settings_controller::set_show_word_count;
use crate::app::app_state::test_support::{note, test_app_with_tabs};
use crate::app::domain::{CharCursor, CursorRange, WorkspaceTab};
use crate::app::services::background_io::{BackgroundIoRequest, serve_analysis_request_for_test};
use eframe::egui;
use std::sync::mpsc::Receiver;

struct Fixture {
    app: ScratchpadApp,
    lane: Receiver<BackgroundIoRequest>,
    _root: tempfile::TempDir,
}

impl Fixture {
    fn new(texts: &[&str]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let tabs = texts
            .iter()
            .map(|text| WorkspaceTab::new(note("a.txt", text)));
        let mut app = test_app_with_tabs(root.path(), tabs.collect());
        set_show_word_count(&mut app, true);
        let lane = app.state.background_io.tx.hold_analysis_lane_for_test();
        Self {
            app,
            lane,
            _root: root,
        }
    }

    /// A frame, and the requests it sent.
    fn frame(&mut self) -> Vec<BackgroundIoRequest> {
        self.app.maintain_word_counts(&egui::Context::default());
        self.lane
            .try_iter()
            .filter(|request| matches!(request, BackgroundIoRequest::CountWords { .. }))
            .collect()
    }

    /// The text and the selection were left alone for long enough.
    fn pause(&mut self) {
        let counts = &mut self.app.state.background_io.word_counts;
        counts.since = counts.since.and_then(|since| since.checked_sub(PAUSE));
    }

    fn serve(&mut self, request: BackgroundIoRequest) {
        let result = serve_analysis_request_for_test(request).unwrap();
        self.app.apply_background_io_result(result);
    }

    /// Frames until nothing more is counted.
    fn settle(&mut self) -> Option<String> {
        self.frame()
            .into_iter()
            .for_each(|request| self.serve(request));
        self.pause();
        for _ in 0..3 {
            self.frame()
                .into_iter()
                .for_each(|request| self.serve(request));
        }
        self.label()
    }

    fn label(&self) -> Option<String> {
        let buffer = self.app.tab_manager.active_tab().unwrap().active_buffer();
        self.app.state.background_io.word_counts.label(buffer.id)
    }

    fn select(&mut self, start: usize, end: usize) {
        let tab = self.app.tab_manager.active_tab_mut().unwrap();
        let id = tab.layout.active_view_id();
        let view = tab.layout.view_mut(id).unwrap();
        view.cursor_range = Some(CursorRange::two(start, end));
    }

    fn insert(&mut self, text: &str) {
        let tab = self.app.tab_manager.active_tab_mut().unwrap();
        let caret = CursorRange::one(CharCursor::new(0));
        let buffer = tab.active_buffer_mut();
        buffer
            .replace_char_ranges_with_undo(&[(0..0, text.to_owned())], caret, caret)
            .unwrap();
    }
}

#[test]
fn the_document_and_the_selection_are_counted_after_a_pause() {
    let mut f = Fixture::new(&["one two three", "four"]);
    assert_eq!(f.label(), None);
    // A document that was not looked at before is counted at once.
    let sent = f.frame();
    assert_eq!(sent.len(), 1);
    for request in sent {
        f.serve(request);
    }
    assert_eq!(f.label().unwrap(), "Words: 3");

    f.insert("zero ");
    assert!(f.frame().is_empty(), "typing goes on");
    assert_eq!(f.label().unwrap(), "Words: 3");
    f.pause();
    assert_eq!(f.settle().unwrap(), "Words: 4");
    assert!(f.frame().is_empty());

    f.select(0, 8);
    assert_eq!(f.settle().unwrap(), "Words: 2 of 4");
    f.select(3, 3);
    assert!(f.frame().is_empty());
    assert_eq!(f.label().unwrap(), "Words: 4");

    f.select(0, 18);
    assert_eq!(f.settle().unwrap(), "Words: 4 of 4");
    assert!(f.frame().is_empty(), "both are the same part, counted once");

    f.app.tab_manager.active_tab_index = 1;
    assert_eq!(f.settle().unwrap(), "Words: 1");
}

#[test]
fn a_count_that_is_overtaken_is_stopped_and_done_again() {
    let mut f = Fixture::new(&["one two three"]);
    let old = f.frame().pop().unwrap();
    f.insert("zero ");
    assert!(f.frame().is_empty(), "one count at a time");
    f.serve(old);
    assert_eq!(f.label(), None);
    f.pause();
    assert_eq!(f.settle().unwrap(), "Words: 4");
}

#[test]
fn of_a_huge_document_only_the_selection_is_counted() {
    let text = "word ".repeat(MAX_BYTES / 5 + 1);
    let mut f = Fixture::new(&[&text]);
    assert!(f.frame().is_empty());
    assert_eq!(f.label(), None);
    // The first selection of a document waits like any other.
    f.select(0, 10);
    assert!(f.frame().is_empty());
    assert_eq!(f.settle().unwrap(), "Words: 2 selected");
}

#[test]
fn nothing_is_counted_with_the_setting_off() {
    let mut f = Fixture::new(&["one two three"]);
    set_show_word_count(&mut f.app, false);
    assert!(f.frame().is_empty());
    assert!(f.app.state.background_io.word_counts.wanted[0].is_none());
}
