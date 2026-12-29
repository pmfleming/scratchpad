//! Saves that meet text which is not whole, or cannot be read.
use super::{FileController, SavePathPurpose, buffer_at, read, test_app, wait_for_background_io};
use crate::app::app_state::test_support::write_file;

const TEXT: &str = "first visible then fully hydrated";

#[test]
fn a_file_that_is_still_loading_is_not_saved_under_any_name() {
    let root = tempfile::tempdir().unwrap();
    let path = write_file(root.path(), "large.txt", TEXT);
    let copy = root.path().join("copy.txt");
    let mut app = test_app(root.path());
    FileController::open_paths_async(&mut app, vec![path.clone()]);
    let index = app.tab_manager.active_tab_index;
    let document = buffer_at(&app, index).id;
    let tabs = app.tab_manager.tabs.len();
    assert!(buffer_at(&app, index).is_loading_preview);

    assert!(!FileController::save_file_as_at(&mut app, index));
    assert!(app.state.pending_save_dialog.is_none(), "no dialog opened");
    for target in [&path, &copy] {
        let save_as = SavePathPurpose::SaveAs {
            format_override: None,
        };
        for purpose in [save_as, SavePathPurpose::SaveCopy] {
            let queued =
                FileController::save_to_chosen_path(&mut app, document, purpose, target.clone());
            assert!(!queued);
        }
    }
    wait_for_background_io(&mut app);

    assert_eq!(read(&path), TEXT);
    assert!(!copy.exists());
    assert_eq!(app.tab_manager.tabs.len(), tabs, "no copy opened");
}
