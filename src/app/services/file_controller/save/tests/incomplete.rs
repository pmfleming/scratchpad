//! Saves that meet text which is not whole, or cannot be read.
use super::{
    FileController, SavePathPurpose, SavedBufferFixture, buffer_at, read, test_app,
    wait_for_background_io,
};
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

/// Opens a file that is UTF-8 up to its last byte, 0xe9.
fn app_with_lossy_file(root: &std::path::Path) -> (crate::app::ScratchpadApp, std::path::PathBuf) {
    let path = root.join("latin.txt");
    let mut bytes = vec![b'a'; 4096];
    bytes.extend_from_slice(b"caf\xe9");
    std::fs::write(&path, bytes).unwrap();
    let mut app = test_app(root);
    FileController::open_paths_async(&mut app, vec![path.clone()]);
    wait_for_background_io(&mut app);
    let index = app.tab_manager.active_tab_index;
    assert!(buffer_at(&app, index).format.has_decoding_warnings);
    (app, path)
}

#[test]
fn a_file_with_unreadable_bytes_is_only_saved_with_a_chosen_encoding() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, path) = app_with_lossy_file(root.path());
    let index = app.tab_manager.active_tab_index;
    let document = buffer_at(&app, index).id;
    let bytes = std::fs::read(&path).unwrap();
    let over_itself = SavePathPurpose::SaveAs {
        format_override: None,
    };

    assert!(!FileController::save_file_at(&mut app, index));
    assert!(!FileController::save_to_chosen_path(
        &mut app,
        document,
        over_itself,
        path.clone()
    ));
    wait_for_background_io(&mut app);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let message = &app.state.status.current.as_ref().unwrap().text;
    assert!(message.contains("Reopen it with"), "{message}");

    assert!(FileController::save_file_with_encoding_at(
        &mut app, index, "UTF-8", None
    ));
    wait_for_background_io(&mut app);
    assert!(read(&path).ends_with("caf\u{fffd}"));
    assert!(!buffer_at(&app, index).format.has_decoding_warnings);
    assert!(FileController::save_file_at(&mut app, index));
}

#[test]
fn text_with_unreadable_bytes_can_be_saved_as_another_file() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, path) = app_with_lossy_file(root.path());
    let bytes = std::fs::read(&path).unwrap();
    let index = app.tab_manager.active_tab_index;
    let other = root.path().join("other.txt");
    assert!(super::save_as(&mut app, index, &other));
    wait_for_background_io(&mut app);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert!(read(&other).ends_with("caf\u{fffd}"));
}

/// The chosen file is a second name of the open one, whose folder cannot be
/// looked at, so neither Save As nor a copy may replace its bytes.
#[cfg(unix)]
#[test]
fn unreadable_bytes_are_kept_where_the_file_may_be_the_open_one() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("locked");
    std::fs::create_dir(&folder).unwrap();
    let (mut app, path) = app_with_lossy_file(&folder);
    let bytes = std::fs::read(&path).unwrap();
    let link = root.path().join("link.txt");
    std::fs::hard_link(&path, &link).unwrap();
    let (index, tabs) = (app.tab_manager.active_tab_index, app.tab_manager.tabs.len());
    if !super::lock(&folder) {
        return;
    }
    assert!(!super::save_as(&mut app, index, &link));
    assert!(!FileController::save_copy_to_path(
        &mut app,
        index,
        link.clone()
    ));
    wait_for_background_io(&mut app);
    super::unlock(&folder);
    assert_eq!(std::fs::read(&link).unwrap(), bytes);
    assert_eq!(app.tab_manager.tabs.len(), tabs);
}

#[test]
fn a_copy_of_text_that_cannot_be_read_is_refused_and_the_tab_stays() {
    let mut f = SavedBufferFixture::new("a.txt", "old", "old");
    let store = f.app.state.persistence.session_store.clone();
    let chunks = store.chunk_store_handle().unwrap();
    let bound = f.buffer_mut().document_mut().bind_store(chunks.clone());
    bound.unwrap();
    f.edit_locally(&"some text.\n".repeat(60_000));
    let tabs = f.app.tab_manager.tabs.as_slice();
    store.persist(tabs, 0, 16.0, false).unwrap();
    store.flush_text_chunks().unwrap();
    chunks.set_limits(0, 0);
    chunks.set_limits(16 * 1024 * 1024, 4 * 1024 * 1024);
    store.exec_for_test("UPDATE chunk_bodies SET body=x'00'");

    let copy = f.directory.path().join("copy.txt");
    let queued = FileController::save_copy_to_path(&mut f.app, 0, copy.clone());
    assert!(!queued && !copy.exists());
    assert_eq!(f.app.tab_manager.tabs.len(), 1);
    let message = &f.app.state.status.current.as_ref().unwrap().text;
    assert_eq!(message, "Could not save this file.");
}
