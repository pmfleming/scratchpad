//! Closing the window while files are being saved.
use super::super::frame::{SavesBeforeExit, window_title};
use super::super::test_support::{
    buffer_mut, close_input, disk_buffer, logic, test_app_with_tabs, ui_harness, write_file,
};
use super::ScratchpadApp;
use crate::app::domain::WorkspaceTab;
use crate::app::services::background_io::BackgroundIoRequest;
use crate::app::services::file_controller::FileController;
use eframe::egui;
use egui_kittest::kittest::Queryable;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

/// An app whose file is being saved on a disk that does not answer.
struct Saving {
    root: tempfile::TempDir,
    path: PathBuf,
    app: ScratchpadApp,
    ctx: egui::Context,
    held: Receiver<BackgroundIoRequest>,
    lane: Sender<BackgroundIoRequest>,
}

impl Saving {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let path = write_file(root.path(), "note.txt", "old");
        let tab = WorkspaceTab::new(disk_buffer(&path, "old"));
        let mut app = test_app_with_tabs(&root.path().join("session"), vec![tab]);
        let ctx = egui::Context::default();
        let _ = logic(&mut app, &ctx, &egui::RawInput::default());
        super::super::test_support::wait_for_background_io(&mut app);
        let buffer = buffer_mut(&mut app);
        buffer.document_mut().insert_direct(0, "new ");
        buffer.is_dirty = true;
        let (held, lane) = app.state.background_io.tx.hold_path_lane_for_test();
        assert!(FileController::save_conflict_overwrite(&mut app, 0));
        Self {
            root,
            path,
            app,
            ctx,
            held,
            lane,
        }
    }
    fn close(&mut self) -> bool {
        let _ = logic(&mut self.app, &self.ctx, &close_input());
        self.app.state.window.close_in_progress
    }
    /// The disk answers; whether the window closes by itself then.
    fn answer(&mut self) -> bool {
        let lanes = &mut self.app.state.background_io.tx;
        lanes.release_path_lane_for_test(&self.held, &self.lane);
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.app.state.background_io.pending_file_saves() > 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(2));
            let _ = logic(&mut self.app, &self.ctx, &egui::RawInput::default());
        }
        let _ = logic(&mut self.app, &self.ctx, &egui::RawInput::default());
        self.app.state.window.close_in_progress
    }
    fn on_disk(&self) -> String {
        std::fs::read_to_string(&self.path).unwrap()
    }
}

#[test]
fn closing_waits_for_a_file_save_and_says_so() {
    let mut saving = Saving::new();
    assert!(!saving.close());
    // The second click of a double click does not close without the save.
    assert!(!saving.close());
    assert_eq!(saving.on_disk(), "old");
    let message = "Finishing 1 file save before closing. Close again to close now.";
    {
        let app = std::mem::replace(
            &mut saving.app,
            super::test_app(&saving.root.path().join("other")),
        );
        let size = egui::vec2(1600.0, 300.0);
        let harness = ui_harness(size, app, crate::app::ui::status_bar::show_status_bar);
        assert!(harness.query_by_label(message).is_some());
        saving.app = harness.into_state();
    }
    assert!(saving.answer(), "{}", window_title(&saving.app));
    assert_eq!(saving.on_disk(), "new old");
    assert!(!buffer_mut(&mut saving.app).is_dirty);
}

#[test]
fn closing_again_does_not_wait_and_keeps_the_text_in_the_session() {
    let mut saving = Saving::new();
    assert!(!saving.close());
    let earlier = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
    saving.app.state.window.saves_before_exit = SavesBeforeExit::Finishing(earlier);
    assert!(saving.close());
    assert_eq!(saving.on_disk(), "old");
    let store = saving.app.state.persistence.session_store.clone();
    let restored = store.load().unwrap().unwrap();
    let buffer = restored.tabs[0].active_buffer();
    assert!(buffer.is_dirty);
    assert_eq!(buffer.text(), "new old");
}

#[test]
fn a_save_that_fails_keeps_the_window_open() {
    let mut saving = Saving::new();
    assert!(!saving.close());
    // A folder in the place of the file cannot be written to.
    std::fs::remove_file(&saving.path).unwrap();
    std::fs::create_dir(&saving.path).unwrap();
    assert!(!saving.answer());
    let window = &saving.app.state.window;
    assert_eq!(window.saves_before_exit, SavesBeforeExit::None);
    assert!(buffer_mut(&mut saving.app).is_dirty);
    assert!(saving.close(), "nothing is being saved any more");
}

#[test]
fn settings_that_cannot_be_saved_stop_a_close_once() {
    let root = tempfile::tempdir().unwrap();
    // A folder in the place of the file cannot be replaced by one.
    let in_the_way = root.path().join("settings/settings.toml/folder");
    std::fs::create_dir_all(&in_the_way).unwrap();
    let mut app = test_app_with_tabs(root.path(), vec![WorkspaceTab::untitled()]);
    let ctx = egui::Context::default();
    let mut close = |app: &mut ScratchpadApp| {
        let _ = logic(app, &ctx, &close_input());
        app.state.window.close_in_progress
    };

    assert!(!close(&mut app));
    let status = app.state.status.current.as_ref().unwrap();
    assert!(status.text.contains("Close again"), "{}", status.text);
    assert!(!close(&mut app), "the second click of a double click");

    let stopped = app.state.window.settings_stopped_exit.as_mut().unwrap();
    *stopped = stopped.checked_sub(Duration::from_secs(1)).unwrap();
    assert!(close(&mut app));
    assert!(in_the_way.exists());
}
