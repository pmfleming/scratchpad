//! Checks of files whose disk does not answer at once.
use super::{
    BufferFreshness, FileController, PendingAction, SavedBufferFixture, wait_for_background_io,
};
use crate::app::app_state::test_support::ui_harness;
use crate::app::app_state::workspace::{pending_action, set_pending_action};
use crate::app::ui::status_bar::show_status_bar;
use eframe::egui;
use egui_kittest::kittest::Queryable;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

/// Frames go on while `ask` runs and after it, although the disk is silent.
fn while_silent(f: &mut SavedBufferFixture, ask: impl FnOnce(&mut SavedBufferFixture)) {
    let disk = hold(f);
    let silent = disk.write().unwrap();
    ask(f);
    for _ in 0..3 {
        f.app.drain_background_io_results();
    }
    assert_eq!(f.app.state.background_io.file_checks.late().len(), 1);
    drop(silent);
    wait_for_background_io(&mut f.app);
    assert_eq!(f.app.state.background_io.file_checks.late().len(), 0);
}

fn hold(f: &mut SavedBufferFixture) -> Arc<RwLock<()>> {
    f.app
        .state
        .background_io
        .file_checks
        .hold_answers_for_test()
}

#[test]
fn a_change_or_a_missing_file_is_noticed_when_the_disk_answers() {
    let mut f = SavedBufferFixture::new("tracked.txt", "saved", "saved");
    std::fs::write(&f.path, "external").unwrap();
    while_silent(&mut f, |f| {
        assert!(!FileController::refresh_active_buffer_disk_state(
            &mut f.app
        ));
        assert_eq!(f.buffer().text(), "saved");
    });
    assert_eq!(f.buffer().text(), "external");

    std::fs::remove_file(&f.path).unwrap();
    while_silent(&mut f, |f| {
        FileController::refresh_active_buffer_disk_state(&mut f.app);
        assert_eq!(f.buffer().freshness, BufferFreshness::AutoReloaded);
    });
    assert_eq!(f.buffer().freshness, BufferFreshness::MissingOnDisk);
}

#[test]
fn an_answer_from_before_another_change_is_asked_for_again() {
    let mut f = SavedBufferFixture::new("tracked.txt", "saved", "saved");
    while_silent(&mut f, |f| {
        FileController::refresh_active_buffer_disk_state(&mut f.app);
        FileController::refresh_active_buffer_disk_state(&mut f.app);
        // As if a save ended meanwhile: "missing" from before it is no news.
        f.buffer_mut().disk_state = None;
    });
    let buffer = f.buffer();
    assert_eq!(buffer.freshness, BufferFreshness::InSync);
    assert!(buffer.disk_state.is_some());
}

#[test]
fn a_save_goes_on_after_the_check_of_its_file() {
    for encoding in [None, Some("UTF-16LE")] {
        let mut f = SavedBufferFixture::dirty("tracked.txt", "saved", "ours");
        while_silent(&mut f, |f| {
            assert!(!match encoding {
                None => FileController::save_file_at(&mut f.app, 0),
                Some(name) => {
                    FileController::save_file_with_encoding_at(&mut f.app, 0, name, Some(false))
                }
            });
            assert_eq!(f.app.state.background_io.pending_file_saves(), 1);
            assert_eq!(f.disk(), "saved");
            // What is typed meanwhile is saved too.
            f.edit_locally("ours, longer");
        });
        let written = std::fs::read(&f.path).unwrap();
        let expected = match encoding {
            None => b"ours, longer".to_vec(),
            Some(_) => "ours, longer"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect(),
        };
        assert_eq!(written, expected);
        assert!(!f.buffer().is_dirty);
        assert_eq!(f.app.state.background_io.pending_file_saves(), 0);
    }
}

#[test]
fn a_save_that_waited_does_not_overwrite_a_changed_file() {
    let mut f = SavedBufferFixture::dirty("tracked.txt", "saved", "ours");
    std::fs::write(&f.path, "theirs").unwrap();
    while_silent(&mut f, |f| {
        assert!(!FileController::save_file_at(&mut f.app, 0));
    });
    assert_eq!(f.disk(), "theirs");
    assert_eq!(f.buffer().freshness, BufferFreshness::ConflictOnDisk);
    let asked = pending_action(&f.app);
    assert!(matches!(asked, Some(PendingAction::SaveConflict { .. })));
}

#[test]
fn a_prompt_is_answered_when_its_save_goes_on() {
    let mut f = SavedBufferFixture::dirty("tracked.txt", "saved", "ours");
    set_pending_action(&mut f.app, Some(PendingAction::CloseTab(0)));
    while_silent(&mut f, |f| {
        assert!(!FileController::save_file_at(&mut f.app, 0));
        assert!(pending_action(&f.app).is_some());
    });
    assert_eq!(f.disk(), "ours");
    assert_eq!(pending_action(&f.app), None);
}

#[test]
fn a_slow_check_and_a_slow_save_are_named_in_the_status_bar() {
    let f = SavedBufferFixture::dirty("tracked.txt", "saved", "ours");
    let SavedBufferFixture {
        directory: _directory,
        path,
        mut app,
    } = f;
    let checks = &mut app.state.background_io.file_checks;
    let disk = checks.hold_answers_for_test();
    let silent = disk.write().unwrap();
    FileController::refresh_active_buffer_disk_state(&mut app);
    let mut harness = ui_harness(egui::vec2(1600.0, 300.0), app, show_status_bar);
    let mut shown = |message: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while harness.query_by_label(message).is_none() {
            assert!(Instant::now() < deadline, "{message}");
            std::thread::sleep(Duration::from_millis(5));
            harness.run_steps(1);
        }
        FileController::save_file_at(harness.state_mut(), 0);
    };
    shown("Checking tracked.txt…");
    shown("Saving tracked.txt…");
    drop(silent);
    let mut app = harness.into_state();
    wait_for_background_io(&mut app);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "ours");
}
