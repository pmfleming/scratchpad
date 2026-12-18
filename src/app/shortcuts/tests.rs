use super::handle_shortcuts;
use crate::app::app_state::{
    ScratchpadApp,
    test_support::{buffer, test_app},
    workspace,
};
use crate::app::commands::{AppCommand, SettingsCommand, handle_command};
use crate::app::domain::{BufferState, SplitAxis, TabManager, ViewId, WorkspaceTab};
use crate::app::shortcut_keymap::ShortcutAction;
use eframe::egui;

fn press(ctx: &egui::Context, app: &mut ScratchpadApp, key: egui::Key, modifiers: egui::Modifiers) {
    ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        },
        |ui| handle_shortcuts(app, ui.ctx()),
    )
    .textures_delta
    .clear();
}

fn zoom_label(app: &ScratchpadApp, view: ViewId) -> String {
    let tab = app.tab_manager.active_tab().unwrap();
    tab.layout.view(view).unwrap().zoom_label()
}

fn line_numbers_visible(app: &ScratchpadApp) -> bool {
    let tab = app.tab_manager.active_tab().unwrap();
    tab.layout.line_numbers_visible()
}

#[test]
fn zoom_shortcuts_are_view_local_and_reset_is_distinct_from_line_numbers() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app(root.path());
    let mut tab = WorkspaceTab::new(BufferState::new("note".into(), "text".into(), None));
    let first = tab.layout.active_view_id();
    let second = tab.split_active_view(SplitAxis::Vertical).unwrap();
    tab.activate_view(first);
    app.tab_manager.set_tabs(vec![tab], 0);
    let baseline = app.state.app_settings.font_size();
    let ctx = egui::Context::default();
    ctx.options_mut(|options| options.zoom_with_keyboard = false);
    let ctrl = egui::Modifiers::CTRL;

    press(&ctx, &mut app, egui::Key::Equals, ctrl);
    assert_eq!(zoom_label(&app, first), "110%");
    let tab = app.tab_manager.active_tab_mut().unwrap();
    tab.activate_view(second);
    press(&ctx, &mut app, egui::Key::Minus, ctrl);
    assert_eq!(zoom_label(&app, second), "90%");
    press(&ctx, &mut app, egui::Key::Num0, ctrl);
    assert_eq!(zoom_label(&app, second), "100%");
    assert_eq!(zoom_label(&app, first), "110%");
    assert!(!line_numbers_visible(&app));
    press(&ctx, &mut app, egui::Key::Num9, ctrl);
    assert!(line_numbers_visible(&app));

    // A rebound reset frees its default key.
    let bindings = &mut app.state.app_settings.shortcuts.bindings;
    bindings.insert("reset_zoom".into(), "alt+r".into());
    press(&ctx, &mut app, egui::Key::Equals, ctrl);
    press(&ctx, &mut app, egui::Key::Num0, ctrl);
    assert_eq!(zoom_label(&app, second), "110%");
    press(&ctx, &mut app, egui::Key::R, egui::Modifiers::ALT);
    assert_eq!(zoom_label(&app, second), "100%");

    // Settings own the keyboard while open.
    handle_command(
        &mut app,
        AppCommand::Settings(SettingsCommand::OpenSettings),
    );
    press(&ctx, &mut app, egui::Key::Equals, ctrl);
    assert_eq!(zoom_label(&app, second), "100%");
    assert_eq!(app.state.app_settings.font_size(), baseline);
}

#[test]
fn configured_utility_keys_reach_their_application_actions() {
    use ShortcutAction as A;
    for action in [
        A::RenameTab,
        A::OpenTextHistory,
        A::OpenEncodingDialog,
        A::OpenStatusHistory,
        A::CopyActivePath,
        A::RevealActivePath,
        A::ToggleTabList,
        A::ToggleTabListAutoHide,
        A::ToggleReadingOrder,
        A::ToggleControlChars,
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut app = test_app(root.path());
        let note = WorkspaceTab::new(BufferState::new("note".into(), "text".into(), None));
        app.tab_manager = TabManager::for_test_tabs(vec![note]);
        app.state.app_settings.workspace.auto_hide_tab_list = false;
        // A collision with the last utility action must preserve dispatch priority.
        let colliding = [A::ToggleControlChars, action].into_iter();
        let bindings = colliding.map(|action| (action.config_key().into(), "alt+q".into()));
        app.state.app_settings.shortcuts.bindings = bindings.collect();
        assert!(!dispatched(action, &app), "{action:?} must start inactive");
        let ctx = egui::Context::default();
        press(&ctx, &mut app, egui::Key::Q, egui::Modifiers::ALT);
        assert!(dispatched(action, &app), "{action:?} was not dispatched");
        assert_eq!(
            buffer(&app).show_control_chars,
            action == A::ToggleControlChars,
            "{action:?}: a key must not dispatch a second utility action",
        );
    }
}

/// Whether the effect of the utility `action` shows in `app`.
fn dispatched(action: ShortcutAction, app: &ScratchpadApp) -> bool {
    use ShortcutAction as A;
    let dialogs = &app.state.dialogs;
    let status = app.state.status.current.as_ref().map(|s| s.text.as_str());
    match action {
        A::RenameTab => workspace::tab_rename_matches_slot(app, 0),
        A::OpenTextHistory => dialogs.text_history.is_open(),
        A::OpenEncodingDialog => dialogs.encoding.is_open(),
        A::OpenStatusHistory => dialogs.status_history.is_open(),
        A::CopyActivePath => status == Some("No file path to copy."),
        // Untitled buffers exercise the safe no-path route, never launch an explorer.
        A::RevealActivePath => status == Some("No file path to reveal."),
        A::ToggleTabList | A::ToggleTabListAutoHide => app.state.app_settings.auto_hide_tab_list(),
        A::ToggleReadingOrder => buffer(app).right_to_left_reading_order,
        A::ToggleControlChars => buffer(app).show_control_chars,
        other => panic!("no check for {other:?}"),
    }
}
