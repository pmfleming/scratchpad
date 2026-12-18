use super::{render_file_actions, render_recently_closed_files};
use crate::app::{
    app_state::{
        ScratchpadApp, settings_controller,
        test_support::{Painted, test_app, ui_harness, wait_for_background_io},
        workspace::lifecycle,
    },
    domain::{BufferState, WorkspaceTab},
    services::{
        file_service::FileService,
        settings_store::{FileOpenDisposition, RecentlyClosedFile},
    },
};
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};
use std::time::{Duration, Instant};

#[test]
fn open_file_submenu_contains_closed_files_without_a_separate_menu_item() {
    for (recent_files, with_entry) in [(true, true), (true, false), (false, true), (false, false)] {
        let root = tempfile::tempdir().unwrap();
        let mut app = test_app(root.path());
        settings_controller::set_recent_files_enabled(&mut app, recent_files);
        if with_entry {
            let mut buffer = BufferState::new("closed note".into(), "retained text".into(), None);
            buffer.is_dirty = true;
            close_only_tab(&mut app, buffer);
        }
        let mut harness = ui_harness(egui::vec2(800.0, 600.0), app, |ui, app| {
            ui.set_max_width(super::TAB_CONTEXT_MENU_WIDTH);
            render_file_actions(ui, app, 0, Some(0), true, true, true);
        });
        let open = if recent_files {
            "Open file"
        } else {
            "Open file here"
        };
        harness.get_by_role_and_label(egui::Role::Button, open);
        assert!(harness.query_by_label("Recently Closed").is_none());
        assert!(harness.query_by_label("closed note").is_none());
        // The first split-row caret belongs to Open File; Save follows it.
        let caret = egui_phosphor::CARET_RIGHT;
        let mut carets = harness.get_all_by_role_and_label(egui::Role::Button, caret);
        carets.next().expect("Open File submenu caret").click();
        drop(carets);
        harness.run_steps(2);
        let label = if with_entry {
            "closed note"
        } else {
            "No recently closed files"
        };
        wait_for_menu_entry(&mut harness, label);
        assert!(harness.query_by_label("Recently Closed").is_none());
        if with_entry {
            click_and_settle(&mut harness, label);
            assert!(open_buffer(harness.state(), |b| b.text() == "retained text").is_some());
        }
    }
}

#[test]
fn recently_closed_menu_has_single_action_rows_and_reopens_retained_and_disk_entries() {
    for (disposition, missing) in [
        (FileOpenDisposition::NewTab, false),
        (FileOpenDisposition::CurrentTab, true),
    ] {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("note.txt");
        let other = root.path().join("other.txt");
        std::fs::write(&path, "disk").unwrap();
        std::fs::write(&other, "other disk").unwrap();
        let mut app = test_app(root.path());
        settings_controller::set_file_open_disposition(&mut app, disposition);
        let mut buffer = BufferState::new("note.txt".into(), "disk".into(), Some(path.clone()));
        buffer.sync_to_disk_state(Some(FileService::read_disk_state(&path).unwrap()));
        buffer.replace_text("unsaved".into());
        (buffer.is_dirty, buffer.is_settings_file) = (true, true);
        let id = buffer.temp_id.clone();
        close_only_tab(&mut app, buffer);
        let disk = FileService::build_buffer_from_file_content(
            &path,
            FileService::read_file(&path).unwrap(),
            Some(FileService::read_disk_state(&path).unwrap()),
        );
        app.tab_manager.set_tabs(vec![WorkspaceTab::new(disk)], 0);
        let closed = RecentlyClosedFile {
            path: other.clone(),
            closed_at_unix_seconds: None,
        };
        app.state.recently_closed_files.push_back(closed);
        if missing {
            std::fs::remove_file(&path).unwrap();
        }
        let mut harness = ui_harness(egui::vec2(1000.0, 700.0), app, |ui, app| {
            render_recently_closed_files(ui, app, 0);
        });
        wait_for_menu_entry(&mut harness, "note.txt");
        assert_closed_menu_layout(&harness, missing);
        click_and_settle(&mut harness, "note.txt");
        let app = harness.state_mut();
        let recovered = open_buffer(app, |buffer| buffer.temp_id == id).unwrap();
        assert_eq!(recovered.text(), "unsaved");
        assert_eq!(recovered.name, "note.txt (recovered)");
        assert!(recovered.path.is_none() && recovered.path_key.is_none());
        assert!(!recovered.is_settings_file);
        assert!(recovered.disk_state.is_none() && recovered.disk_content_digest.is_none());
        crate::app::services::session_manager::persist_session_now(app).unwrap();
        let archives = app.state.persistence.session_store.closed_tabs().unwrap();
        assert!(archives.is_empty());
        click_and_settle(&mut harness, "other.txt");
        assert!(
            harness
                .state()
                .tab_manager
                .find_tab_by_path(&other)
                .is_some()
        );
        let on_disk = std::fs::read_to_string(&path).ok();
        assert_eq!(on_disk.as_deref(), (!missing).then_some("disk"));
    }
}

/// Makes `buffer` the only tab, closes it and waits for its archive.
fn close_only_tab(app: &mut ScratchpadApp, buffer: BufferState) {
    app.tab_manager.set_tabs(vec![WorkspaceTab::new(buffer)], 0);
    lifecycle::perform_close_tab(app, 0);
    wait_for_background_io(app);
}

fn open_buffer(
    app: &ScratchpadApp,
    matches: impl Fn(&BufferState) -> bool,
) -> Option<&BufferState> {
    let mut buffers = app
        .tab_manager
        .tabs
        .as_slice()
        .iter()
        .flat_map(WorkspaceTab::buffers);
    buffers.find(|buffer| matches(buffer))
}

fn click_and_settle(harness: &mut Harness<'_, ScratchpadApp>, label: &str) {
    harness
        .get_by_role_and_label(egui::Role::Button, label)
        .click_accesskit();
    harness.run_steps(2);
    wait_for_background_io(harness.state_mut());
}

fn assert_closed_menu_layout(harness: &Harness<'_, ScratchpadApp>, missing: bool) {
    let rows = harness.get_all_by_role_and_label(egui::Role::Button, "note.txt");
    assert_eq!(
        rows.count(),
        1,
        "archive path must not be duplicated as disk-only entry"
    );
    assert_eq!(harness.get_all_by_role(egui::Role::Button).count(), 2);
    for removed in ["Pin", "Archived text", "Files on disk"] {
        assert!(harness.query_by_label(removed).is_none());
    }
    let painted = Painted::of(&harness.output().shapes);
    let position = |label: &str| {
        let mut texts = painted.texts.iter().map(|(_, text)| text);
        let text = texts.find(|text| text.galley.text() == label);
        text.unwrap_or_else(|| panic!("missing painted label: {label}"))
            .pos
    };
    assert_eq!(position("note.txt").x, position("other.txt").x);
    position(egui_phosphor::DOT);
    position(if missing {
        egui_phosphor::FILE_X
    } else {
        egui_phosphor::FILE
    });
}

fn wait_for_menu_entry(harness: &mut Harness<'_, ScratchpadApp>, label: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while harness.query_by_label(label).is_none() {
        assert!(Instant::now() < deadline, "menu did not show {label}");
        std::thread::sleep(Duration::from_millis(1));
        harness.run_steps(1);
    }
}
