use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::{
    buffer, buffer_mut, close_tab, logic, note, tab_names, test_app, test_app_with_tabs,
};
use crate::app::domain::WorkspaceTab;
use eframe::egui;

/// The app's idle frames on a clock of their own.
struct Clock {
    ctx: egui::Context,
    now: f64,
}

impl Clock {
    fn new() -> Self {
        Self {
            ctx: egui::Context::default(),
            now: 10.0,
        }
    }

    fn pass(&mut self, app: &mut ScratchpadApp, seconds: f64) {
        self.now += seconds;
        let input = egui::RawInput {
            time: Some(self.now),
            ..Default::default()
        };
        self.ctx.run_ui(input, |_| {}).textures_delta.clear();
        super::maintain(app, &self.ctx);
    }
}

fn app_with(names_and_texts: &[(&str, &str)]) -> (tempfile::TempDir, ScratchpadApp) {
    let root = tempfile::tempdir().unwrap();
    let tabs = names_and_texts
        .iter()
        .map(|(name, text)| WorkspaceTab::new(note(name, text)))
        .collect();
    let app = test_app_with_tabs(root.path(), tabs);
    (root, app)
}

#[test]
fn the_name_follows_when_typing_pauses() {
    let (_root, mut app) = app_with(&[("Untitled", "")]);
    let mut clock = Clock::new();
    clock.pass(&mut app, 0.1);
    for text in ["B", "Bu", "Buy milk"] {
        buffer_mut(&mut app).replace_text(text.into());
        clock.pass(&mut app, 0.3);
        assert_eq!(buffer(&app).name, "Untitled", "{text}: still typing");
    }
    app.tab_manager.clear_session_dirty();
    clock.pass(&mut app, 0.6);
    assert_eq!(buffer(&app).name, "Buy milk");
    assert!(app.tab_manager.session_dirty, "the name is to be saved");
    buffer_mut(&mut app).replace_text(String::new());
    clock.pass(&mut app, 0.1);
    clock.pass(&mut app, 0.6);
    assert_eq!(buffer(&app).name, "Untitled");
}

#[test]
fn the_name_follows_when_another_note_becomes_active_or_the_note_is_closed() {
    let (_root, mut app) = app_with(&[("Untitled", "one"), ("Untitled", "two")]);
    let mut clock = Clock::new();
    clock.pass(&mut app, 0.1);
    assert_eq!(
        tab_names(&app),
        ["one", "Untitled"],
        "named when first shown"
    );
    buffer_mut(&mut app).replace_text("changed".into());
    clock.pass(&mut app, 0.1);
    app.tab_manager.set_active_tab_index_clamped(1);
    clock.pass(&mut app, 0.1);
    assert_eq!(tab_names(&app), ["changed", "two"]);
    buffer_mut(&mut app).replace_text("last words".into());
    clock.pass(&mut app, 0.1);
    close_tab(&mut app, 1);
    let closed = app.state.persistence.session_store.closed_tabs().unwrap();
    assert_eq!(closed[0].name, "last words");
}

#[test]
fn a_name_the_user_gave_stays_and_so_does_the_name_of_a_file() {
    let (root, mut app) = app_with(&[("mine", "text"), ("file.txt", "text")]);
    let path = root.path().join("file.txt");
    std::fs::write(&path, "text").unwrap();
    app.tab_manager.tabs.as_mut_slice()[1]
        .active_buffer_mut()
        .set_path(Some(path));
    let mut clock = Clock::new();
    for tab in [0, 1] {
        app.tab_manager.set_active_tab_index_clamped(tab);
        clock.pass(&mut app, 0.1);
        buffer_mut(&mut app).replace_text("other words".into());
        clock.pass(&mut app, 0.1);
        clock.pass(&mut app, 0.6);
    }
    assert_eq!(tab_names(&app), ["mine", "file.txt"]);
}

#[test]
fn renaming_a_note_ends_its_automatic_name() {
    let (_root, mut app) = app_with(&[("Untitled", "first line")]);
    let mut clock = Clock::new();
    clock.pass(&mut app, 0.1);
    assert_eq!(buffer(&app).name, "first line");
    assert!(
        crate::app::services::file_controller::FileController::rename_tab(&mut app, 0, "chosen")
    );
    buffer_mut(&mut app).replace_text("another line".into());
    clock.pass(&mut app, 0.1);
    clock.pass(&mut app, 0.6);
    assert_eq!(buffer(&app).name, "chosen.txt");
}

#[test]
fn an_automatic_name_is_restored_and_goes_on_following_the_text() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let mut clock = Clock::new();
    clock.pass(&mut app, 0.1);
    let mut edited = note("Untitled", "");
    edited.replace_text("# Oslo\nday 1".into());
    edited.is_dirty = true;
    app.tab_manager.set_tabs(vec![WorkspaceTab::new(edited)], 0);
    clock.pass(&mut app, 0.1);
    crate::app::services::session_manager::persist_session_now(&mut app).unwrap();
    drop(app);

    let mut app = test_app(root.path());
    let ctx = egui::Context::default();
    for _ in 0..500 {
        logic(&mut app, &ctx, &egui::RawInput::default());
        if !app.startup_restore_pending() && !buffer(&app).text().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(tab_names(&app), ["Oslo"]);
    let mut clock = Clock::new();
    clock.pass(&mut app, 0.1);
    buffer_mut(&mut app).replace_text("# Bergen".into());
    clock.pass(&mut app, 0.1);
    clock.pass(&mut app, 0.6);
    assert_eq!(tab_names(&app), ["Bergen"]);
}

#[test]
fn closing_a_note_whose_name_is_due_closes_that_note_when_tabs_sort_by_name() {
    use crate::app::services::settings_store::TabOrderMode;
    let (_root, mut app) = app_with(&[("a", ""), ("b", ""), ("Untitled", "")]);
    app.state.app_settings.workspace.tab_order_mode = TabOrderMode::FileName;
    app.tab_manager.set_active_tab_index_clamped(2);
    let mut clock = Clock::new();
    clock.pass(&mut app, 0.1);
    let at = app.tab_manager.active_tab_index;
    buffer_mut(&mut app).replace_text("0 comes first".into());
    clock.pass(&mut app, 0.1);
    close_tab(&mut app, at);
    let mut left = tab_names(&app);
    left.sort();
    assert_eq!(left, ["a", "b"]);
}
