use super::{CanonicalPathKey, FileService, SessionStore};
use crate::app::app_state::test_support::loaded_buffer;
use crate::app::domain::buffer::PieceSource;
use crate::app::domain::{BufferState, CursorRange, SplitAxis, WorkspaceTab};
use std::path::PathBuf;

/// Replaces chars `range` of `buffer` by `text` as an unsaved edit.
fn edit_unsaved(buffer: &mut BufferState, range: std::ops::Range<usize>, text: &str) {
    let changes = [(range, text.into())];
    let (before, after) = (CursorRange::default(), CursorRange::default());
    buffer
        .document_mut()
        .replace_char_ranges_with_undo(&changes, before, after)
        .unwrap();
    buffer.is_dirty = true;
}

/// A store in `root/session` whose only content is the closed tab of
/// `root/file.txt` ("original" on disk), edited to "unsaved" when `dirty`;
/// the file's path and the archive's token.
fn archived(dirty: bool) -> (tempfile::TempDir, SessionStore, PathBuf, String) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("file.txt");
    std::fs::write(&path, "original").unwrap();
    let mut buffer = BufferState::new("file.txt".into(), "original".into(), Some(path.clone()));
    buffer.sync_to_disk_state(Some(FileService::read_disk_state(&path).unwrap()));
    if dirty {
        edit_unsaved(&mut buffer, 0..8, "unsaved");
    }
    let store = SessionStore::new(root.path().join("session"));
    let token = store
        .archive_for_test(&[&WorkspaceTab::new(buffer)])
        .remove(0);
    (root, store, path, token)
}

/// The source of the newest history entry of `tab`'s active document.
fn newest_source(tab: &WorkspaceTab) -> PieceSource {
    let document = tab.active_buffer().document();
    document.history_entries().last().unwrap().source
}

/// Checks the active buffer of `tab`: its document id, path and text.
fn assert_buffer(tab: &WorkspaceTab, id: &str, path: Option<&PathBuf>, text: &str) {
    let buffer = tab.active_buffer();
    assert_eq!(buffer.temp_id, id, "{text}");
    assert_eq!(buffer.path.as_ref(), path, "{text}");
    assert_eq!(buffer.text(), text);
}

/// Undoes the newest operation of `tab`'s active document; its text then.
fn undone(tab: &mut WorkspaceTab) -> String {
    let buffer = tab.active_buffer_mut();
    buffer.document_mut().undo_last_operation().unwrap();
    buffer.text()
}

#[test]
fn reopened_split_keeps_identities_and_retains_changed_files_previous_states() {
    for missing_other in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("clean.txt");
        let other_path = root.path().join("other.txt");
        std::fs::write(&path, "original clean").unwrap();
        std::fs::write(&other_path, "original other").unwrap();
        let mut tab = WorkspaceTab::new(loaded_buffer(&path));
        let mut other = loaded_buffer(&other_path);
        if !missing_other {
            edit_unsaved(&mut other, 0..0, "unsaved ");
        }
        tab.open_buffer_as_split(other, SplitAxis::Vertical, true, 0.5)
            .unwrap();
        let original_ids: Vec<_> = tab.buffers().map(|buffer| buffer.temp_id.clone()).collect();
        let store = SessionStore::new(root.path().join("session"));
        let token = store.archive_for_test(&[&tab]).remove(0);
        std::fs::write(&path, "external clean").unwrap();
        if missing_other {
            std::fs::remove_file(&other_path).unwrap();
        }
        let tab = store.reopen_archive(&token).unwrap();
        assert_eq!(tab.layout.views().len(), 2);
        assert!(
            tab.buffers()
                .all(|buffer| original_ids.contains(&buffer.temp_id))
        );
        let buffer = |name: &str| tab.buffers().find(|buffer| buffer.name.starts_with(name));
        let clean = buffer("clean.txt").unwrap();
        assert_eq!(clean.path.as_ref(), Some(&path));
        assert_eq!(clean.text(), "external clean");
        assert!(!clean.is_dirty);
        assert_eq!(clean.document().operation_undo_depth(), 2);
        let mut document = clean.document().clone();
        document.undo_last_operation().unwrap();
        assert_eq!(document.extract_text(), "original clean");
        let other = buffer("other.txt").unwrap();
        if missing_other {
            assert_eq!(other.text(), "original other");
            assert!(other.path.is_none());
            assert!(other.is_dirty);
        } else {
            assert_eq!(other.text(), "unsaved original other");
            assert_eq!(other.path.as_ref(), Some(&other_path));
            assert_eq!(other.document().operation_undo_depth(), 2);
        }
        store.persist(&[tab], 0, 14.0, false).unwrap();
        assert!(store.closed_tabs().unwrap().is_empty());
    }
}

#[test]
fn previously_observed_conflict_is_not_loaded_again_on_reopen() {
    use crate::app::services::session_store::activity::ActivityKind;
    let (root, store, path, token) = archived(true);
    let live = store.reopen_archive(&token).unwrap();
    let id = live.active_buffer().temp_id.clone();
    store.persist(&[live], 0, 14.0, false).unwrap();
    std::fs::write(&path, "conflict version").unwrap();
    let restored = store.load().unwrap().unwrap();
    let mut app = crate::app::app_state::test_support::test_app(root.path());
    app.wait_for_background_io_idle();
    app.state.persistence.session_store = store.clone();
    app.tab_manager.set_tabs(restored.tabs, 0);
    app.wait_for_background_io_idle();
    let restored = app.tab_manager.tabs.as_slice();
    let buffer = restored[0].active_buffer();
    assert_eq!(buffer.text(), "unsaved");
    assert_eq!(
        buffer.freshness,
        crate::app::domain::BufferFreshness::ConflictOnDisk
    );
    let pending = &app.state.persistence.pending_activity;
    assert!(pending.iter().any(|e| e.kind == ActivityKind::DiskConflict));
    let token = store.archive_for_test(&[&restored[0]]).remove(0);
    let reopened = store.reopen_archive(&token).unwrap();
    let buffer = reopened.active_buffer();
    assert_eq!(
        (buffer.temp_id.as_str(), buffer.text().as_str()),
        (id.as_str(), "unsaved")
    );
    assert!(buffer.is_dirty);
    // Returning to an older disk version is still an external edit relative to
    // the most recently observed version, even when it matches the saved baseline.
    std::fs::write(&path, "original").unwrap();
    let reopened = store.reopen_archive(&token).unwrap();
    assert_eq!(reopened.active_buffer().text(), "original");
    assert_eq!(newest_source(&reopened), PieceSource::External);
}

#[test]
fn path_claimed_during_reopen_keeps_the_original_tree_without_the_staged_external_edit() {
    use crate::app::{
        app_state::{
            test_support::{test_app, wait_for_background_io},
            workspace::lifecycle::install_archive,
        },
        services::session_manager,
    };
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("note.txt");
    std::fs::write(&path, "saved").unwrap();
    let mut app = test_app(root.path());
    wait_for_background_io(&mut app);
    let mut original =
        FileService::buffer_from_observed(&path, FileService::read_observed_file(&path).unwrap());
    original
        .document_mut()
        .replace_exact_with_history("unsaved");
    original.is_dirty = true;
    let id = original.temp_id.clone();
    let history = original.document().history_entries().len();
    app.tab_manager
        .set_tabs(vec![WorkspaceTab::new(original)], 0);
    session_manager::persist_session_now(&mut app).unwrap();
    let store = app.state.persistence.session_store.clone();
    app.tab_manager.set_tabs(vec![], 0);
    session_manager::persist_session_now(&mut app).unwrap();
    std::fs::write(&path, "external").unwrap();
    let reopened = store
        .reopen_target(super::RetainedTarget::Document(id.clone()), &[])
        .unwrap();
    let owner = BufferState::new("owner".into(), "owner".into(), Some(path.clone()));
    app.tab_manager.set_tabs(vec![WorkspaceTab::new(owner)], 0);
    assert!(install_archive(&mut app, reopened));
    let tabs = app.tab_manager.tabs.as_slice();
    let mut buffers = tabs.iter().flat_map(|t| t.buffers());
    let b = buffers.find(|b| b.temp_id == id).unwrap();
    assert_eq!(b.text(), "unsaved");
    assert!(b.path.is_none());
    assert_eq!(b.document().history_entries().len(), history);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "external");
}

/// Reopening the archive of [`archived`] while the file changes on disk:
/// the disk text with the retained text one undo below, for an archive,
/// a cold tab and a path; a claimed path detaches; a failed read changes
/// nothing; a deleted file leaves the retained text.
#[test]
fn retained_reopen_preserves_history_through_disk_changes_claims_failures_and_retry() {
    for dirty in [false, true] {
        let (_root, store, path, token) = archived(dirty);
        let retained = if dirty { "unsaved" } else { "original" };
        let mut tab = store.reopen_archive(&token).unwrap();
        let id = tab.active_buffer().temp_id.clone();
        assert_buffer(&tab, &id, Some(&path), retained);
        if dirty {
            assert_eq!(undone(&mut tab), "original");
        }
        // Same length: modification metadata alone cannot detect the change.
        std::fs::write(&path, "external").unwrap();
        let mut tab = store.reopen_archive(&token).unwrap();
        assert_buffer(&tab, &id, Some(&path), "external");
        assert_eq!(newest_source(&tab), PieceSource::External);
        assert_eq!(undone(&mut tab), retained);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "external");
        let archives = store.closed_tabs().unwrap().len();
        assert_eq!(archives, 1, "reads retain the archive");
        assert_claimed_and_cold_reopen(&store, &token, &path, &id, retained);
        assert_failed_and_retried_reopen(&store, &token, &path, &id, retained);
    }
}

/// The archive reopened with its path claimed elsewhere: detached, the
/// retained text, no external edit; then a cold tab of the path after a new
/// disk version: that version, the retained text one undo below.
fn assert_claimed_and_cold_reopen(
    store: &SessionStore,
    token: &str,
    path: &PathBuf,
    id: &str,
    retained: &str,
) {
    let claimed = [CanonicalPathKey::from_path(path)];
    let tab = store.reopen_archive_with_claimed(token, &claimed).unwrap();
    assert_buffer(&tab, id, None, retained);
    let entries = tab.active_buffer().document().history_entries();
    assert!(
        !entries
            .iter()
            .any(|entry| entry.source == PieceSource::External)
    );
    let (shell, cold) = store.cold_tab_for_path(path).unwrap().unwrap();
    assert_buffer(&shell, id, Some(path), "");
    std::fs::write(path, "new disk version").unwrap();
    let (mut tab, _) = store.restore_cold_session_tab(cold).unwrap();
    assert_buffer(&tab, id, Some(path), "new disk version");
    assert_eq!(undone(&mut tab), retained);
}

/// A directory at the path (a non-NotFound error even under a privileged
/// user) fails every reopen and keeps the archive; the file back reopens the
/// retained text; the file deleted reopens it detached and dirty.
fn assert_failed_and_retried_reopen(
    store: &SessionStore,
    token: &str,
    path: &PathBuf,
    id: &str,
    retained: &str,
) {
    std::fs::remove_file(path).unwrap();
    std::fs::create_dir(path).unwrap();
    assert!(store.reopen_archive(token).is_err());
    assert!(store.reopen_path_with_claimed(path, &[]).is_err());
    let (_, cold) = store.cold_tab_for_path(path).unwrap().unwrap();
    assert!(store.restore_cold_session_tab(cold).is_err());
    assert_eq!(store.closed_tabs().unwrap().len(), 1);
    std::fs::remove_dir(path).unwrap();
    std::fs::write(path, "original").unwrap();
    let tab = store.reopen_path_with_claimed(path, &[]).unwrap().unwrap();
    assert_buffer(&tab, id, Some(path), retained);
    std::fs::remove_file(path).unwrap();
    let tab = store.reopen_archive(token).unwrap();
    assert_buffer(&tab, id, None, retained);
    assert!(tab.active_buffer().is_dirty);
}

#[test]
fn a_file_is_reopened_in_the_encoding_chosen_for_it() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("latin.txt");
    let latin = |last: &[u8]| [&b"plain line\n".repeat(400), last].concat();
    std::fs::write(&path, latin(b"caf\xe9")).unwrap();
    let content = FileService::read_file_with_encoding(&path, "windows-1252").unwrap();
    let state = FileService::read_disk_state(&path).ok();
    let buffer = FileService::build_buffer_from_file_content(&path, content, state);
    let store = SessionStore::new(root.path().join("session"));
    for (on_disk, last) in [(b"caf\xe9", "café"), (b"cl\xe9s", "clés")] {
        std::fs::write(&path, latin(on_disk)).unwrap();
        let tab = WorkspaceTab::new(buffer.clone());
        let token = store.archive_for_test(&[&tab]).remove(0);
        let reopened = store.reopen_archive(&token).unwrap();
        let reopened = reopened.active_buffer();
        assert!(reopened.text().ends_with(last), "{last}");
        assert_eq!(reopened.format.encoding_name, "windows-1252");
    }
}
