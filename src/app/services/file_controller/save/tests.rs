use super::{FileController, FileService, PathBuf, ScratchpadApp, default_save_as_file_name};
use super::{SaveDialogState, SavePathPurpose};
use crate::app::app_state::test_support::{test_app, wait_for_background_io};
use crate::app::domain::{BufferFreshness, BufferState, PendingAction, TabManager, WorkspaceTab};
use eframe::egui;
use std::sync::mpsc::Sender;

mod observation;
mod reload;

struct SavedBufferFixture {
    directory: tempfile::TempDir,
    path: PathBuf,
    app: ScratchpadApp,
}

impl SavedBufferFixture {
    fn new(file_name: &str, disk_text: &str, buffer_text: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(file_name);
        std::fs::write(&path, disk_text).unwrap();
        let app = app_with_buffer(
            directory.path(),
            saved_buffer(file_name, buffer_text, path.clone()),
        );

        Self {
            directory,
            path,
            app,
        }
    }

    fn dirty(file_name: &str, disk_text: &str, buffer_text: &str) -> Self {
        let mut fixture = Self::new(file_name, disk_text, buffer_text);
        fixture.app.tab_manager.tabs.as_mut_slice()[0]
            .active_buffer_mut()
            .is_dirty = true;
        fixture
    }
}

fn app_with_buffer(root: &std::path::Path, buffer: BufferState) -> ScratchpadApp {
    app_with_tabs(root, vec![WorkspaceTab::new(buffer)])
}

fn app_with_tabs(root: &std::path::Path, tabs: Vec<WorkspaceTab>) -> ScratchpadApp {
    let mut app = test_app(root);
    app.tab_manager = TabManager::for_test_tabs(tabs);
    app
}

fn saved_buffer(name: &str, text: &str, path: PathBuf) -> BufferState {
    let mut buffer = BufferState::new(name.to_owned(), text.to_owned(), Some(path.clone()));
    buffer.sync_to_disk_state(FileService::read_disk_state(&path).ok());
    buffer
}

#[test]
fn saving_an_existing_path_or_confirmed_conflict_clears_only_the_written_dirty_state() {
    for overwrite in [false, true] {
        let mut fixture = SavedBufferFixture::dirty("tracked.txt", "original", "ours");
        let queued = if overwrite {
            fixture.app.tab_manager.tabs.as_mut_slice()[0]
                .active_buffer_mut()
                .mark_conflict_on_disk(FileService::read_disk_state(&fixture.path).ok());
            FileController::save_conflict_overwrite(&mut fixture.app, 0)
        } else {
            FileController::save_file_at(&mut fixture.app, 0)
        };
        assert!(queued, "overwrite={overwrite}");
        assert!(
            fixture.app.tab_manager.tabs.as_slice()[0]
                .active_buffer()
                .is_dirty
        );
        wait_for_background_io(&mut fixture.app);
        assert_eq!(std::fs::read_to_string(&fixture.path).unwrap(), "ours");
        let buffer = fixture.app.tab_manager.tabs.as_slice()[0].active_buffer();
        assert!(!buffer.is_dirty);
        assert_eq!(buffer.freshness, BufferFreshness::InSync);
        assert!(buffer.disk_state.is_some());
    }
}

#[test]
fn save_existing_path_stops_when_dirty_buffer_conflicts_with_disk() {
    let mut fixture = SavedBufferFixture::dirty("tracked.txt", "original", "ours");
    let view_id = fixture.app.tab_manager.tabs.as_slice()[0]
        .layout
        .active_view_id;
    std::fs::write(&fixture.path, "theirs").unwrap();

    assert!(!FileController::save_file_at(&mut fixture.app, 0));
    wait_for_background_io(&mut fixture.app);

    assert_eq!(std::fs::read_to_string(&fixture.path).unwrap(), "theirs");
    assert_eq!(
        fixture.app.tab_manager.tabs.as_slice()[0]
            .active_buffer()
            .freshness,
        BufferFreshness::ConflictOnDisk
    );
    assert_eq!(
        crate::app::app_state::workspace::accessors::pending_action(&fixture.app),
        Some(PendingAction::SaveConflict {
            tab_index: 0,
            view_id
        })
    );
}

#[test]
fn save_with_encoding_failure_leaves_file_and_buffer_state_unchanged() {
    let mut fixture = SavedBufferFixture::dirty("ansi.txt", "old", "plain 😀");

    assert!(FileController::save_file_with_encoding_at(
        &mut fixture.app,
        0,
        "windows-1252",
        None
    ));
    wait_for_background_io(&mut fixture.app);

    assert_eq!(std::fs::read_to_string(&fixture.path).unwrap(), "old");
    assert!(
        fixture.app.tab_manager.tabs.as_slice()[0]
            .active_buffer()
            .is_dirty
    );
    assert_eq!(
        fixture.app.tab_manager.tabs.as_slice()[0]
            .active_buffer()
            .format
            .encoding_name,
        "UTF-8"
    );
}

#[test]
fn save_as_path_assignment_uses_written_disk_state() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("new-name.txt");
    let buffer = BufferState::new("Untitled".to_owned(), "content".to_owned(), None);
    let mut app = app_with_buffer(directory.path(), buffer);

    assert!(FileController::save_buffer_to_path(
        &mut app,
        0,
        path.clone(),
        true,
        None
    ));
    wait_for_background_io(&mut app);

    let buffer = app.tab_manager.tabs.as_slice()[0].active_buffer();
    assert_eq!(buffer.path.as_deref(), Some(path.as_path()));
    assert_eq!(buffer.name, "new-name.txt");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "content");
    assert!(buffer.disk_state.is_some());
}

#[test]
fn save_as_to_own_path_preserves_ownership_after_replacement() {
    let mut fixture = SavedBufferFixture::dirty("own.txt", "old", "replacement");
    let id = fixture.app.tab_manager.tabs.as_slice()[0]
        .active_buffer()
        .id;
    assert!(FileController::save_buffer_to_path(
        &mut fixture.app,
        0,
        fixture.path.clone(),
        true,
        None
    ));
    wait_for_background_io(&mut fixture.app);
    let key = crate::app::CanonicalPathKey::from_path(&fixture.path);
    assert_eq!(fixture.app.tab_manager.path_owner(&key).unwrap().0, id);
    assert_eq!(
        std::fs::read_to_string(&fixture.path).unwrap(),
        "replacement"
    );
    assert!(
        !fixture.app.tab_manager.tabs.as_slice()[0]
            .active_buffer()
            .is_dirty
    );
}

#[test]
fn overlapping_save_as_is_rejected_before_writing_a_second_path() {
    let directory = tempfile::tempdir().unwrap();
    let first_path = directory.path().join("first.txt");
    let second_path = directory.path().join("second.txt");
    let buffer = BufferState::new("Untitled".to_owned(), "content".to_owned(), None);
    let mut app = app_with_buffer(directory.path(), buffer);

    assert!(FileController::save_buffer_to_path(
        &mut app,
        0,
        first_path.clone(),
        true,
        None
    ));
    assert!(!FileController::save_buffer_to_path(
        &mut app,
        0,
        second_path.clone(),
        true,
        None
    ));
    wait_for_background_io(&mut app);

    assert_eq!(
        app.tab_manager.tabs.as_slice()[0]
            .active_buffer()
            .path
            .as_deref(),
        Some(first_path.as_path())
    );
    assert_eq!(std::fs::read_to_string(first_path).unwrap(), "content");
    assert!(!second_path.exists());
}

#[test]
fn save_as_to_already_open_path_activates_existing_owner() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("existing.txt");
    std::fs::write(&path, "existing").unwrap();
    let untitled = BufferState::new("Untitled".to_owned(), "new".to_owned(), None);
    let open_owner = saved_buffer("existing.txt", "existing", path.clone());
    let mut app = app_with_tabs(
        directory.path(),
        vec![WorkspaceTab::new(untitled), WorkspaceTab::new(open_owner)],
    );
    let owner_view_id = app.tab_manager.tabs.as_slice()[1].layout.active_view_id();

    assert!(!FileController::save_buffer_to_path(
        &mut app,
        0,
        path.clone(),
        true,
        None
    ));

    assert_eq!(app.tab_manager.active_tab_index, 1);
    assert_eq!(
        app.tab_manager.tabs.as_slice()[1].layout.active_view_id(),
        owner_view_id
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "existing");
    assert_eq!(
        app.tab_manager.tabs.as_slice()[0].active_buffer().path,
        None
    );
}

#[test]
fn save_as_and_rename_refuse_another_buffers_hard_link_alias() {
    let root = tempfile::tempdir().unwrap();
    let owner = root.path().join("owner.txt");
    let alias = root.path().join("alias.txt");
    let source = root.path().join("source.txt");
    std::fs::write(&owner, "preserve").unwrap();
    std::fs::hard_link(&owner, &alias).unwrap();
    std::fs::write(&source, "ours").unwrap();
    let mut app = app_with_tabs(
        root.path(),
        vec![
            WorkspaceTab::new(saved_buffer("source.txt", "ours", source.clone())),
            WorkspaceTab::new(saved_buffer("owner.txt", "preserve", owner.clone())),
        ],
    );
    assert!(!FileController::save_buffer_to_path(
        &mut app,
        0,
        alias.clone(),
        true,
        None
    ));
    assert_eq!(app.tab_manager.active_tab_index, 1);
    assert!(!FileController::rename_tab(&mut app, 0, "alias.txt"));
    assert_eq!(std::fs::read_to_string(&owner).unwrap(), "preserve");
    assert_eq!(std::fs::read_to_string(&alias).unwrap(), "preserve");
    assert_eq!(std::fs::read_to_string(&source).unwrap(), "ours");
}

#[test]
fn save_completion_keeps_dirty_state_when_buffer_changed_while_write_was_pending() {
    let mut fixture = SavedBufferFixture::dirty("tracked.txt", "old", "saved");

    assert!(FileController::save_file_at(&mut fixture.app, 0));
    assert!(
        crate::app::app_state::workspace::editing::insert_text_in_active_view(
            &mut fixture.app,
            "er"
        )
    );
    wait_for_background_io(&mut fixture.app);

    assert_eq!(std::fs::read_to_string(&fixture.path).unwrap(), "saved");
    let buffer = fixture.app.tab_manager.tabs.as_slice()[0].active_buffer();
    assert_eq!(buffer.text(), "saveder");
    assert!(buffer.is_dirty);
    assert_eq!(buffer.freshness, BufferFreshness::InSync);
}

#[test]
fn default_save_as_file_name_adds_txt_only_when_missing_extension() {
    assert_eq!(default_save_as_file_name(""), "untitled.txt");
    assert_eq!(default_save_as_file_name("notes"), "notes.txt");
    assert_eq!(default_save_as_file_name("notes.md"), "notes.md");
}

#[test]
fn save_as_copy_creates_a_distinct_document_and_keeps_the_conflicted_original() {
    let mut fixture = SavedBufferFixture::dirty("original.txt", "disk", "local");
    fixture.app.tab_manager.tabs.as_mut_slice()[0]
        .active_buffer_mut()
        .markdown = true;
    let original = fixture.app.tab_manager.tabs.as_slice()[0]
        .active_buffer()
        .temp_id
        .clone();
    let path = fixture.directory.path().join("copy.txt");
    assert!(FileController::save_copy_to_path(
        &mut fixture.app,
        0,
        path.clone()
    ));
    wait_for_background_io(&mut fixture.app);
    assert_eq!(std::fs::read_to_string(&fixture.path).unwrap(), "disk");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "local");
    let source = fixture
        .app
        .tab_manager
        .tabs
        .as_slice()
        .iter()
        .flat_map(|t| t.buffers())
        .find(|b| b.temp_id == original)
        .unwrap();
    assert_eq!(source.path.as_ref(), Some(&fixture.path));
    assert!(source.is_dirty);
    let copy = fixture
        .app
        .tab_manager
        .active_tab()
        .unwrap()
        .active_buffer();
    assert_ne!(copy.temp_id, original);
    assert!(!copy.is_dirty);
    assert!(copy.markdown, "a copy keeps the Markdown display");
}

#[test]
fn save_with_encoding_can_add_and_remove_a_utf8_byte_order_mark() {
    let mut fixture = SavedBufferFixture::dirty("bom.txt", "old", "text");
    for (bom, expected) in [
        (Some(true), b"\xEF\xBB\xBFtext".as_slice()),
        // `None` keeps the mark the previous save wrote.
        (None, b"\xEF\xBB\xBFtext".as_slice()),
        (Some(false), b"text".as_slice()),
    ] {
        fixture.app.tab_manager.tabs.as_mut_slice()[0]
            .active_buffer_mut()
            .is_dirty = true;
        assert!(FileController::save_file_with_encoding_at(
            &mut fixture.app,
            0,
            "UTF-8",
            bom
        ));
        wait_for_background_io(&mut fixture.app);
        assert_eq!(std::fs::read(&fixture.path).unwrap(), expected, "{bom:?}");
        assert_eq!(
            fixture.app.tab_manager.tabs.as_slice()[0]
                .active_buffer()
                .format
                .has_bom,
            expected.starts_with(b"\xEF\xBB\xBF")
        );
    }
}

// The save dialog runs on its own thread; these tests stand in for it by
// sending its answer through the channel the UI polls.
fn dirty_untitled(text: &str) -> WorkspaceTab {
    let mut buffer = BufferState::new("draft".to_owned(), text.to_owned(), None);
    buffer.is_dirty = true;
    WorkspaceTab::new(buffer)
}

fn dirty_saved(directory: &std::path::Path, name: &str, text: &str) -> WorkspaceTab {
    let path = directory.join(name);
    std::fs::write(&path, "on disk").unwrap();
    let mut buffer = saved_buffer(name, text, path);
    buffer.is_dirty = true;
    WorkspaceTab::new(buffer)
}

/// Puts a save dialog for tab `index` in place, as `request_save_path` would.
fn open_dialog(app: &mut ScratchpadApp, index: usize) -> Sender<Option<PathBuf>> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.state.pending_save_dialog = Some(SaveDialogState {
        rx,
        buffer_id: app.tab_manager.tabs.as_slice()[index].active_buffer().id,
        purpose: SavePathPurpose::SaveAs {
            format_override: None,
        },
        prompt: app.tab_manager.pending_action,
    });
    tx
}

fn poll(app: &mut ScratchpadApp) {
    FileController::poll_save_dialog(app, &egui::Context::default());
}

fn view_of(app: &ScratchpadApp, index: usize) -> crate::app::domain::ViewId {
    app.tab_manager.tabs.as_slice()[index].layout.active_view_id
}

#[test]
fn chosen_path_saves_remembers_the_folder_and_closes_the_prompted_tab() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = app_with_tabs(
        directory.path(),
        vec![dirty_untitled("draft text"), dirty_untitled("other")],
    );
    app.tab_manager.pending_action = Some(PendingAction::CloseTab(0));
    let tx = open_dialog(&mut app, 0);

    poll(&mut app);
    assert!(app.state.pending_save_dialog.is_some(), "still open");
    assert_eq!(app.tab_manager.tabs.as_slice().len(), 2);

    let target = directory.path().join("chosen.txt");
    tx.send(Some(target.clone())).unwrap();
    poll(&mut app);
    wait_for_background_io(&mut app);

    assert!(app.state.pending_save_dialog.is_none());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "draft text");
    assert_eq!(app.tab_manager.pending_action, None);
    assert_eq!(app.tab_manager.tabs.as_slice().len(), 1);
    assert_eq!(
        app.state.app_settings.workspace.last_save_folder.as_deref(),
        Some(directory.path())
    );
}

#[test]
fn a_prompt_dismissed_while_the_dialog_was_open_is_not_acted_on() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = app_with_tabs(
        directory.path(),
        vec![dirty_untitled("draft text"), dirty_untitled("other")],
    );
    app.tab_manager.pending_action = Some(PendingAction::CloseTab(0));
    let tx = open_dialog(&mut app, 0);
    app.tab_manager.pending_action = None;

    let target = directory.path().join("kept.txt");
    tx.send(Some(target.clone())).unwrap();
    poll(&mut app);
    wait_for_background_io(&mut app);

    assert_eq!(std::fs::read_to_string(&target).unwrap(), "draft text");
    assert_eq!(app.tab_manager.tabs.as_slice().len(), 2);
    let saved = app.tab_manager.tabs.as_slice()[0].active_buffer();
    assert_eq!(saved.path.as_deref(), Some(target.as_path()));
    assert!(!saved.is_dirty);
}

#[test]
fn cancelling_keeps_the_prompt_and_the_document_unsaved() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = app_with_tabs(directory.path(), vec![dirty_untitled("draft text")]);
    app.tab_manager.pending_action = Some(PendingAction::CloseTab(0));
    let tx = open_dialog(&mut app, 0);

    tx.send(None).unwrap();
    poll(&mut app);

    assert_eq!(
        app.tab_manager.pending_action,
        Some(PendingAction::CloseTab(0))
    );
    let buffer = app.tab_manager.tabs.as_slice()[0].active_buffer();
    assert!(buffer.is_dirty && buffer.path.is_none());
    assert_eq!(app.state.app_settings.workspace.last_save_folder, None);
}

#[test]
fn save_all_waits_for_the_dialog_then_saves_the_rest_even_after_cancel() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = app_with_tabs(
        directory.path(),
        vec![
            dirty_untitled("draft text"),
            dirty_saved(directory.path(), "later.txt", "later text"),
        ],
    );
    // A dialog already open for the untitled tab stands in for the one Save
    // All would open; Save All must stop there instead of blocking.
    let tx = open_dialog(&mut app, 0);
    crate::app::app_state::workspace_controller::save_all_files(&mut app);
    wait_for_background_io(&mut app);
    let later = directory.path().join("later.txt");
    assert_eq!(std::fs::read_to_string(&later).unwrap(), "on disk");
    assert!(app.state.pending_save_dialog.is_some());
    assert_eq!(app.state.save_all_remaining, vec![view_of(&app, 1)]);

    tx.send(None).unwrap();
    poll(&mut app);
    wait_for_background_io(&mut app);

    assert_eq!(std::fs::read_to_string(&later).unwrap(), "later text");
    assert!(app.state.save_all_remaining.is_empty());
    assert!(app.tab_manager.tabs.as_slice()[0].active_buffer().is_dirty);
}
