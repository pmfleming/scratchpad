//! The editor while the disk does not deliver the text on screen.
use super::super::super::editor_content::native_editor::editor_widget_id;
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::{
    Painted, app_ui_harness, close_input, logic, note, test_app_with_tabs,
};
use crate::app::commands::{AppCommand, WorkspaceCommand, handle_command};
use crate::app::domain::{BufferState, EditorViewState, TextDocument, WorkspaceTab};
use crate::app::services::chunk_store::{ChunkStoreHandle, ImportContext};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::sync::RwLockWriteGuard;
use std::time::{Duration, Instant};

const LINES: usize = 100_000;

/// The window with a note on screen and, in the second tab, a document whose
/// text is on a disk that a test keeps from answering.
struct Window {
    _root: tempfile::TempDir,
    store: ChunkStoreHandle,
    harness: Harness<'static, ScratchpadApp>,
}

impl Window {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let mut app = test_app_with_tabs(root.path(), Vec::new());
        let session = app.state.persistence.session_store.clone();
        let store = session.chunk_store_handle().unwrap();
        let path = root.path().join("stored.txt");
        let text: String = (0..LINES)
            .flat_map(|line| [format!("line {line:06} "), "word ".repeat(10), "\n".into()])
            .collect();
        std::fs::write(&path, text).unwrap();
        let context = ImportContext {
            store: Some(store.clone()),
            ..Default::default()
        };
        let (document, _) = TextDocument::import_utf8_file(&path, 0, &context).unwrap();
        session.flush_text_chunks().unwrap();
        let mut stored = BufferState::new("stored".into(), String::new(), None);
        *stored.document_mut() = document;
        app.tab_manager.set_tabs(
            [note("first", "a note"), stored]
                .map(WorkspaceTab::new)
                .into(),
            0,
        );
        let mut window = Self {
            _root: root,
            harness: app_ui_harness(app),
            store,
        };
        window.forget_text();
        window.store.hurry_frames_for_test();
        window
    }
    /// Whole frames, as the window runs them; whether it closes.
    fn frames(&mut self, count: usize, input: &egui::RawInput) -> bool {
        let ctx = self.harness.ctx.clone();
        for _ in 0..count {
            let _ = logic(self.harness.state_mut(), &ctx, input);
            self.harness.run_steps(1);
        }
        self.harness.state().state.window.close_in_progress
    }
    fn idle(&mut self, count: usize) {
        self.frames(count, &egui::RawInput::default());
    }
    fn stored(&mut self) -> &mut BufferState {
        let tab = &mut self.harness.state_mut().tab_manager.tabs.as_mut_slice()[1];
        tab.active_buffer_mut()
    }
    fn forget_text(&mut self) {
        self.store.set_limits(0, 0);
        self.store.set_limits(16 * 1024 * 1024, 4 * 1024 * 1024);
    }
    fn show_tab(&mut self, index: usize) {
        handle_command(
            self.harness.state_mut(),
            AppCommand::Workspace(WorkspaceCommand::ActivateTab { index }),
        );
        self.idle(3);
    }
    fn view(&self) -> &EditorViewState {
        let tab = &self.harness.state().tab_manager.tabs.as_slice()[1];
        tab.layout.active_view().unwrap()
    }
    fn text_starts_with(&self, start: &str) -> bool {
        let tab = &self.harness.state().tab_manager.tabs.as_slice()[1];
        let tree = tab.active_buffer().document().piece_tree();
        tree.try_extract_range(0..start.len()).unwrap() == start
    }
    fn shows(&self, text: &str) -> bool {
        let painted = Painted::of(&self.harness.output().shapes);
        painted
            .texts
            .iter()
            .any(|(_, run)| run.galley.text().contains(text))
    }
    fn type_text(&mut self, text: &str) {
        self.harness.event(egui::Event::Text(text.into()));
        self.idle(1);
    }
    /// Runs frames until `done`, as the text that arrives has the window do.
    #[track_caller]
    fn frames_until(&mut self, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(self) {
            assert!(Instant::now() < deadline, "the text did not appear");
            std::thread::sleep(Duration::from_millis(2));
            self.idle(1);
        }
    }
}

/// Runs `body` while the disk of `window` is silent.
fn while_silent(window: &mut Window, body: impl FnOnce(&mut Window)) {
    let disk = window.store.disk_answers_for_test();
    let silent: RwLockWriteGuard<'_, ()> = disk.write().unwrap();
    body(window);
    drop(silent);
}

#[test]
fn a_tab_is_shown_at_once_and_its_text_when_the_disk_answers() {
    let mut window = Window::new();
    while_silent(&mut window, |window| {
        window.show_tab(1);
        assert!(!window.shows("line 000000"));
        assert!(!window.shows("Text unavailable"));
        // The editor is there, holds the focus, and the rest works.
        let editor = editor_widget_id(window.view().id);
        assert!(window.harness.ctx.memory(|memory| memory.has_focus(editor)));
        window.show_tab(0);
        assert!(window.shows("a note"));
        window.show_tab(1);
        std::thread::sleep(crate::app::services::chunk_store::SHOWN_AFTER);
        window.idle(2);
        assert!(
            window
                .harness
                .query_by_label("Waiting for the disk…")
                .is_some()
        );
    });
    window.frames_until(|window| window.shows("line 000000"));
}

#[test]
fn what_is_typed_before_the_text_is_there_is_applied_in_order() {
    let mut window = Window::new();
    while_silent(&mut window, |window| {
        window.show_tab(1);
        window.type_text("ab");
        window.harness.key_press(egui::Key::Backspace);
        window.idle(1);
        window.type_text("c");
        assert_eq!(window.view().deferred_editor_events.len(), 3);
    });
    window.frames_until(|window| window.shows("acline 000000"));
    assert!(window.view().deferred_editor_events.is_empty());
    assert!(window.text_starts_with("acline 000000"));
}

#[test]
fn the_view_moves_to_text_that_comes_later() {
    let mut window = Window::new();
    window.show_tab(1);
    window.frames_until(|window| window.shows("line 000000"));
    window.idle(3);
    window.forget_text();
    let last = format!("line {:06}", LINES - 1);
    while_silent(&mut window, |window| {
        window
            .harness
            .key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::End);
        window.idle(4);
        assert!(!window.shows(&last));
        window.type_text("the end");
    });
    window.frames_until(|window| window.shows("the end"));
    assert!(window.shows(&last));
    // It stays there while the text is away once more.
    window.idle(3);
    let place = |window: &Window| {
        let scroll = &window.view().scroll;
        (
            scroll.anchor(),
            scroll.extent().height,
            scroll.horizontal_px(),
        )
    };
    let before = place(&window);
    window.forget_text();
    while_silent(&mut window, |window| {
        window.idle(3);
        assert!(!window.shows(&last));
        assert_eq!(place(window), before);
    });
    window.frames_until(|window| window.shows(&last));
    window.idle(3);
    assert_eq!(place(&window), before);
}

#[test]
fn the_window_closes_when_input_that_waited_in_another_tab_is_applied() {
    let mut window = Window::new();
    while_silent(&mut window, |window| {
        window.show_tab(1);
        window.type_text("typed ");
        window.show_tab(0);
        assert!(!window.frames(1, &close_input()));
        assert!(!window.frames(3, &egui::RawInput::default()));
    });
    window.frames_until(|window| window.view().deferred_editor_events.is_empty());
    assert!(window.text_starts_with("typed line 000000"));
    assert!(window.frames(1, &egui::RawInput::default()));
}

#[test]
fn a_markdown_document_waits_for_its_text_too() {
    let _guard = crate::app::capacity_metrics::markdown_work_guard();
    let mut window = Window::new();
    window.stored().markdown = true;
    while_silent(&mut window, |window| {
        window.show_tab(1);
        window.type_text("# ");
    });
    window.frames_until(|window| window.shows("# line 000000"));
}

#[test]
fn text_that_cannot_be_read_is_not_waited_for() {
    let mut window = Window::new();
    let tree = window.stored().document().piece_tree();
    tree.inject_read_failure_for_test();
    window.show_tab(1);
    window.frames_until(|window| window.shows("Text unavailable"));
}
