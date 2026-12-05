//! Sideways scrolling through the whole app with Markdown off: the wrap
//! width does not depend on the sideways offset.
use super::super::support::repeat_line_to_target_size;
use super::PROSE_PARAGRAPH;
use super::canvas_support::{canvas, harness_with, rows, settle, snapshot, wheel, wrap_width};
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
