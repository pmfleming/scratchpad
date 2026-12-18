use super::{CloseButton, egui, theme, widget_ids};
use crate::app::app_state::test_support::{Painted, apply_test_theme};
use egui_kittest::{Harness, kittest::Queryable};

#[test]
fn close_buttons_share_hover_and_activation_in_both_themes_and_sizes() {
    for (dark, positioned) in [(false, false), (false, true), (true, false), (true, true)] {
        let show = move |ui: &mut egui::Ui, clicks: &mut usize| {
            let button = CloseButton::new("Close example");
            let response = if positioned {
                let rect =
                    egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::Vec2::splat(18.0));
                button.show_at(ui, rect, widget_ids::root_id("close-example"))
            } else {
                button
                    .size(egui::vec2(36.0, 30.0))
                    .show(ui, "close-example")
            };
            *clicks += usize::from(response.clicked());
        };
        let mut harness = Harness::builder()
            .with_size(egui::vec2(240.0, 120.0))
            .with_context_setup(move |ctx| apply_test_theme(ctx, dark))
            .build_ui_state(show, 0);
        let label = format!("dark: {dark}, positioned: {positioned}");
        harness.run();
        let rect = harness.get_by_label("Close example").rect();
        let highlighted = |harness: &Harness<'_, usize>| {
            Painted::of(&harness.output().shapes).any_rect(|shape| {
                shape.rect == rect
                    && shape.fill == theme::CLOSE_HOVER_BG
                    && shape.corner_radius == egui::CornerRadius::ZERO
                    && shape.stroke == egui::Stroke::NONE
            })
        };
        assert!(!highlighted(&harness), "{label}: at rest");
        harness.event(egui::Event::PointerMoved(rect.center()));
        harness.run_steps(2);
        assert!(highlighted(&harness), "{label}: hover");
        harness.get_by_label("Close example").click();
        harness.run_steps(2);
        assert_eq!(*harness.state(), 1, "{label}: click");
        harness.event(egui::Event::PointerMoved(egui::pos2(200.0, 100.0)));
        harness.get_by_label("Close example").focus();
        harness.run_steps(2);
        assert!(
            !highlighted(&harness),
            "{label}: focus alone does not highlight"
        );
        harness.key_press(egui::Key::Space);
        harness.run_steps(2);
        assert_eq!(*harness.state(), 2, "{label}: Space");
    }
}
