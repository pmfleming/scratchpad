use super::{open_list, overflow_harness};
use crate::app::app_state::test_support::apply_test_theme;
use crate::app::ui::tab_strip::markdown_label::markdown_label_color;
use crate::app::ui::tab_strip::markdown_label::tests::drawn_tab;
use eframe::egui;

#[test]
fn overflow_rows_show_markdown_view_like_the_tab_strip() {
    let root = tempfile::tempdir().unwrap();
    let (mut harness, _) = overflow_harness(root.path());
    harness.state_mut().tab_manager.tabs.as_mut_slice()[1]
        .buffers
        .buffer
        .markdown = true;
    open_list(&mut harness);
    let ctx = egui::Context::default();
    apply_test_theme(&ctx, harness.ctx.global_style().visuals.dark_mode);
    let mut markdown = egui::Color32::PLACEHOLDER;
    let settings = &harness.state().state.app_settings;
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        markdown = markdown_label_color(ui, settings);
    });
    output.textures_delta.clear();
    let plain = drawn_tab(&harness, "alpha.txt").0;
    assert_ne!(plain, markdown);
    for (label, look) in [
        ("beta.txt", (markdown, true)),
        ("alpha.txt", (plain, false)),
        ("gamma.txt", (plain, false)),
    ] {
        assert_eq!(drawn_tab(&harness, label), look, "{label}");
    }
}
