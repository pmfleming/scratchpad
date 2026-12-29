//! Files that change between the check before a save and the write itself.
use super::{FileController, SavedBufferFixture, read, wait_for_background_io};
use crate::app::app_state::workspace::pending_action;
use crate::app::domain::{BufferFreshness, PendingAction};

/// Saves `f` with `save`, and lets `meanwhile` happen before the file is written.
fn save_after(
    f: &mut SavedBufferFixture,
    save: impl FnOnce(&mut SavedBufferFixture) -> bool,
    meanwhile: impl FnOnce(&SavedBufferFixture),
) {
    let (held, lane) = f.app.state.background_io.tx.hold_path_lane_for_test();
    assert!(save(f));
    meanwhile(f);
    let lanes = &mut f.app.state.background_io.tx;
    lanes.release_path_lane_for_test(&held, &lane);
    wait_for_background_io(&mut f.app);
}

fn asks_about_the_conflict(f: &SavedBufferFixture) -> bool {
    matches!(
        pending_action(&f.app),
        Some(PendingAction::SaveConflict { .. })
    )
}

#[test]
fn a_file_changed_while_its_save_waits_is_kept_and_asked_about() {
    let mut f = SavedBufferFixture::dirty("a.txt", "old", "ours");
    save_after(
        &mut f,
        |f| FileController::save_file_at(&mut f.app, 0),
        |f| std::fs::write(&f.path, "external").unwrap(),
    );
    assert_eq!(f.disk(), "external");
    assert_eq!(f.buffer().freshness, BufferFreshness::ConflictOnDisk);
    assert!(f.buffer().is_dirty && asks_about_the_conflict(&f));

    assert!(FileController::save_conflict_overwrite(&mut f.app, 0));
    wait_for_background_io(&mut f.app);
    assert_eq!(f.disk(), "ours");
}

#[test]
fn a_file_changed_again_after_the_answer_to_overwrite_is_asked_about_again() {
    let mut f = SavedBufferFixture::dirty("a.txt", "old", "ours");
    std::fs::write(&f.path, "second").unwrap();
    FileController::save_file_at(&mut f.app, 0);
    wait_for_background_io(&mut f.app);
    crate::app::app_state::workspace::set_pending_action(&mut f.app, None);
    save_after(
        &mut f,
        |f| FileController::save_conflict_overwrite(&mut f.app, 0),
        |f| std::fs::write(&f.path, "and a third").unwrap(),
    );
    assert_eq!(f.disk(), "and a third");
    assert!(asks_about_the_conflict(&f));
}

#[test]
fn a_file_removed_while_its_save_waits_is_not_made_again_without_asking() {
    let mut f = SavedBufferFixture::dirty("a.txt", "old", "ours");
    save_after(
        &mut f,
        |f| FileController::save_file_with_encoding_at(&mut f.app, 0, "windows-1252", None),
        |f| std::fs::remove_file(&f.path).unwrap(),
    );
    assert!(!f.path.exists());
    assert_eq!(f.buffer().freshness, BufferFreshness::MissingOnDisk);
    assert!(asks_about_the_conflict(&f));
}

#[test]
fn a_file_that_was_only_touched_is_saved_after_all() {
    let mut f = SavedBufferFixture::new("a.txt", "old", "old");
    f.edit_locally("ours");
    save_after(
        &mut f,
        |f| FileController::save_file_at(&mut f.app, 0),
        |f| {
            let file = std::fs::File::options().write(true).open(&f.path);
            let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
            file.unwrap().set_modified(later).unwrap();
        },
    );
    assert_eq!(f.disk(), "ours");
    assert!(!f.buffer().is_dirty);
}

#[test]
fn a_change_made_before_a_rename_is_noticed_after_it() {
    let mut f = SavedBufferFixture::new("a.txt", "old", "old");
    f.edit_locally("ours");
    std::fs::write(&f.path, "external").unwrap();
    assert!(FileController::rename_tab(&mut f.app, 0, "b.txt"));
    FileController::save_file_at(&mut f.app, 0);
    wait_for_background_io(&mut f.app);
    assert_eq!(read(&f.directory.path().join("b.txt")), "external");
    assert!(asks_about_the_conflict(&f));
}
