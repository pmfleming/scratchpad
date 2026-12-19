use super::{open_list, overflow_harness};
use crate::app::app_state::test_support::{Painted, apply_test_theme};
use crate::app::ui::tab_strip::markdown_label::{MARKDOWN_VIEW_ON, markdown_label_color};
use eframe::egui;
use egui_kittest::kittest::{NodeT, Queryable};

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
    let mut expected = None;
    let settings = &harness.state().state.app_settings;
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
        expected = Some(markdown_label_color(ui, settings));
    });
    output.textures_delta.clear();
    let painted = Painted::of(&harness.output().shapes);
    let color = |label: &str| {
        painted.text(label).unwrap().galley.job.sections[0]
            .format
            .color
    };
    for (label, markdown) in [
        ("beta.txt", true),
        ("alpha.txt", false),
        ("gamma.txt", false),
    ] {
        assert_eq!(color(label) == expected.unwrap(), markdown, "{label}");
        let node = harness.get_by_role_and_label(egui::Role::Tab, label);
        let description = node.accesskit_node().description().unwrap_or_default();
        assert_eq!(description.contains(MARKDOWN_VIEW_ON), markdown, "{label}");
    }
}
