//! Sideways scrolling through the whole app with Markdown off: the wrap
//! width does not depend on the sideways offset.
use super::super::support::repeat_line_to_target_size;
use super::PROSE_PARAGRAPH;
use super::canvas_support::{
    assert_caret_visible, canvas, caret, char_index, harness_with, key, place_caret, rows, settle,
    snapshot, type_text, wheel, wrap_width,
};
use eframe::egui;

/// With word wrap on and padding around the text, the scroll content is a
/// little wider than the pane, so a sideways wheel moves the content for
/// the frame it arrives in (the tile puts it back at x = 0 afterwards). The
/// wrap width, and so every row, must not change in that frame.
#[test]
fn a_sideways_wheel_with_word_wrap_on_never_changes_the_wrap_width() {
    let text = repeat_line_to_target_size(PROSE_PARAGRAPH, 64 * 1024);
    for padding in [0, 16, 32] {
        let mut harness = harness_with(&text, false, |app| {
            app.state.app_settings.editor.word_wrap = true;
            app.state.app_settings.editor.editor_gutter = padding;
        });
        settle(&mut harness, 3);
        let wrap = wrap_width(&harness);
        let before = rows(&snapshot(&harness));
        for delta in [-60.0, -400.0, 400.0] {
            wheel(&mut harness, egui::vec2(delta, 0.0));
            for frame in 0..20 {
                assert_eq!(
                    wrap_width(&harness),
                    wrap,
                    "padding {padding}, wheel {delta}, frame {frame}"
                );
                assert_eq!(rows(&snapshot(&harness)), before, "padding {padding}");
                settle(&mut harness, 1);
            }
            assert_eq!(canvas(&harness).x, 0.0, "padding {padding}");
        }
    }
}

/// Short lines, then a line far wider than the pane ending in "needle",
/// then short lines again.
fn long_line_text() -> String {
    let mut text = String::new();
    for line in 0..30 {
        text.push_str(&format!("Short line {line}.\n"));
    }
    text.push_str(&"a long line of words ".repeat(60));
    text.push_str("needle end\n");
    for line in 0..30 {
        text.push_str(&format!("After {line}.\n"));
    }
    text
}

fn long_line_harness(line_numbers: bool) -> super::EditorFrameHarness {
    let mut harness = harness_with(&long_line_text(), false, |app| {
        app.state.app_settings.editor.word_wrap = false;
    });
    let tab = harness.app_mut().tab_manager.active_tab_mut().expect("tab");
    tab.layout.set_line_numbers_visible(line_numbers);
    settle(&mut harness, 3);
    let start = char_index(&harness, "a long line");
    place_caret(&mut harness, start);
    settle(&mut harness, 10);
    harness
}

/// With word wrap off, revealing the caret on a line wider than the pane
/// leaves it inside the pane, whether line numbers are shown or not: End,
/// Home, typing at the end of the line, and find-next landing off-screen.
#[test]
fn the_caret_is_revealed_inside_the_pane_with_and_without_line_numbers() {
    let none = egui::Modifiers::NONE;
    for line_numbers in [true, false] {
        let context = |step: &str| format!("{step}, line numbers {line_numbers}");
        let mut harness = long_line_harness(line_numbers);
        key(&mut harness, egui::Key::End, none);
        settle(&mut harness, 30);
        assert!(canvas(&harness).x > 100.0, "{}", context("End scrolls"));
        assert_caret_visible(&harness, &context("End"));
        type_text(&mut harness, "xyz");
        settle(&mut harness, 30);
        assert_caret_visible(&harness, &context("typing at the end"));
        key(&mut harness, egui::Key::Home, none);
        settle(&mut harness, 30);
        assert_caret_visible(&harness, &context("Home"));
        assert_eq!(
            canvas(&harness).x,
            0.0,
            "{}",
            context("Home shows the gutter")
        );

        let app = harness.app_mut();
        crate::app::app_state::search_controller::open_search(app);
        crate::app::app_state::search_controller::set_search_query(app, "needle");
        super::super::support::wait_for_app_state_search_matches(app, 1);
        crate::app::app_state::search_controller::select_next_search_match(app);
        settle(&mut harness, 30);
        assert_eq!(caret(&harness), char_index(&harness, "needle") + 6);
        assert_caret_visible(&harness, &context("find next"));
    }
}
