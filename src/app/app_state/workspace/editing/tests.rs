use super::{
    active_buffer_can_redo_text_operation, active_buffer_can_undo_text_operation,
    active_buffer_transaction_label, copy_selected_text_in_active_view,
    cut_selected_text_in_active_view, delete_selected_text_in_active_view,
    insert_text_in_active_view, redo_active_buffer_text_operation, select_all_in_active_view,
    toggle_active_buffer_control_chars, toggle_active_buffer_reading_order,
    undo_active_buffer_text_operation,
};
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::{named_tabs, test_app, test_app_with_tabs};
use crate::app::domain::view::LayoutCacheKey;
use crate::app::domain::{BufferState, SearchHighlightState, SplitAxis, TabManager, WorkspaceTab};
use eframe::egui;

#[test]
fn display_toggles_affect_only_active_buffer_and_its_views() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = test_app(directory.path());
    let mut tab = WorkspaceTab::untitled();
    let active_view = tab.layout.active_view_id;
    let active_buffer = tab.active_buffer().id;
    tab.split_active_view(SplitAxis::Vertical).unwrap();
    let other_view = tab
        .open_buffer_as_split(
            BufferState::new("other".to_owned(), "other".to_owned(), None),
            SplitAxis::Vertical,
            false,
            0.5,
        )
        .unwrap();
    assert!(tab.activate_view(active_view));
    seed_layout_caches(&mut tab);
    app.tab_manager = TabManager::for_test_tabs(vec![tab]);

    toggle_active_buffer_reading_order(&mut app);
    assert!(app.tab_manager.session_dirty);
    let tab = app.tab_manager.active_tab().unwrap();
    assert!(tab.active_buffer().right_to_left_reading_order);
    assert!(
        !tab.buffer_for_view(other_view)
            .unwrap()
            .right_to_left_reading_order
    );
    for view in &tab.layout.views {
        assert_eq!(
            view.layout_cache.is_empty(),
            view.buffer_id == active_buffer
        );
    }

    app.tab_manager.clear_session_dirty();
    toggle_active_buffer_control_chars(&mut app);
    assert!(app.tab_manager.session_dirty);
    let tab = app.tab_manager.active_tab().unwrap();
    assert!(tab.active_buffer().show_control_chars);
    assert!(!tab.buffer_for_view(other_view).unwrap().show_control_chars);

    toggle_active_buffer_control_chars(&mut app);
    toggle_active_buffer_reading_order(&mut app);
    let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
    assert!(!buffer.show_control_chars);
    assert!(!buffer.right_to_left_reading_order);
}

#[test]
fn clipboard_edits_and_undo_redo_round_trip_in_the_active_view() {
    let directory = tempfile::tempdir().unwrap();
    let mut app = test_app_with_tabs(directory.path(), named_tabs(&["notes.txt"]));
    let text = |app: &ScratchpadApp| app.tab_manager.active_tab().unwrap().active_buffer().text();
    assert!(!active_buffer_can_undo_text_operation(&app));

    assert!(insert_text_in_active_view(&mut app, "hello"));
    assert!(select_all_in_active_view(&mut app));
    assert_eq!(
        copy_selected_text_in_active_view(&app).as_deref(),
        Some("hello")
    );
    assert_eq!(
        cut_selected_text_in_active_view(&mut app).as_deref(),
        Some("hello")
    );
    assert_eq!(text(&app), "");
    assert!(insert_text_in_active_view(&mut app, "bye"));
    assert!(select_all_in_active_view(&mut app));
    assert!(delete_selected_text_in_active_view(&mut app));
    assert_eq!(text(&app), "");

    assert!(undo_active_buffer_text_operation(&mut app));
    assert_eq!(text(&app), "bye");
    assert!(active_buffer_can_redo_text_operation(&app));
    assert!(redo_active_buffer_text_operation(&mut app));
    assert_eq!(text(&app), "");
    assert_eq!(
        active_buffer_transaction_label(&app).as_deref(),
        Some("notes.txt")
    );
    assert_eq!(
        app.state
            .status
            .current
            .as_ref()
            .map(|status| status.text.as_str()),
        Some("Redid last text operation in notes.txt.")
    );
}

fn seed_layout_caches(tab: &mut WorkspaceTab) {
    let ctx = egui::Context::default();
    ctx.run_ui(egui::RawInput::default(), |ui| {
        let galley = ui.painter().layout_no_wrap(
            "sample".to_owned(),
            egui::FontId::default(),
            egui::Color32::WHITE,
        );
        for view in &mut tab.layout.views {
            view.layout_cache.insert(
                LayoutCacheKey {
                    revision: 0,
                    char_range: 0..6,
                    font_family: egui::FontFamily::Proportional,
                    font_size_bits: 14.0_f32.to_bits(),
                    wrap_width_bits: f32::INFINITY.to_bits(),
                    word_wrap: false,
                    show_control_chars: false,
                    right_to_left_reading_order: false,
                    text_color: egui::Color32::WHITE,
                    dark_mode: true,
                    selection_highlight: None,
                    search_highlights: SearchHighlightState::default(),
                    replacement_preview_signature: 0,
                    markdown: None,
                },
                galley.clone(),
                6,
            );
        }
    })
    .drop_without_applying_deltas();
}

/// The line count after a menu insertion and its undo and redo is the
/// text's, for LF, CRLF and CR-only text, and so are the line-ending
/// counts (each mutation's metadata applied once, in its direction).
#[test]
fn undo_and_redo_keep_the_line_count_and_line_endings_exact() {
    let directory = tempfile::tempdir().unwrap();
    for (text, inserted) in [
        ("a\nb\nc", "\nx"),
        ("a\r\nb\r\nc", "\r\nx"),
        ("a\rb\rc", "\rx"),
    ] {
        let mut app = test_app_with_tabs(directory.path(), named_tabs(&["notes.txt"]));
        app.tab_manager
            .active_tab_mut()
            .unwrap()
            .active_buffer_mut()
            .replace_text(text.to_owned());
        let check = |app: &ScratchpadApp, lines: usize, step: &str| {
            let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
            let fresh = BufferState::new("fresh".to_owned(), buffer.text(), None);
            assert_eq!(buffer.line_count(), lines, "{text:?} {step}");
            assert_eq!(
                buffer.format.line_ending_counts, fresh.format.line_ending_counts,
                "{text:?} {step}"
            );
        };
        check(&app, 3, "before");
        assert!(insert_text_in_active_view(&mut app, inserted));
        check(&app, 4, "inserted");
        assert!(undo_active_buffer_text_operation(&mut app));
        check(&app, 3, "undone");
        assert!(redo_active_buffer_text_operation(&mut app));
        check(&app, 4, "redone");
        assert!(undo_active_buffer_text_operation(&mut app));
        check(&app, 3, "undone again");
    }
}
