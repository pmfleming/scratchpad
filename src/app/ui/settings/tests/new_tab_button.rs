//! The New Tab button chooser beside the tab position chooser.
use super::{
    EditorAppearanceSource, SettingsUi, app, appearance, egui, reset_settings_layout_measurements,
    settings, settings_control_measurements,
};
use crate::app::app_state::test_support::ui_harness;
use crate::app::services::settings_store::{NewTabButton, TabListPosition};
use egui_kittest::kittest::{NodeT, Queryable};

#[test]
fn the_chooser_names_the_ends_of_the_current_side_at_every_scale() {
    let positions = ["Top", "Bottom", "Left", "Right"];
    for (position, captions) in [
        (TabListPosition::Top, ["Left", "Right", "Hidden"]),
        (TabListPosition::Bottom, ["Left", "Right", "Hidden"]),
        (TabListPosition::Left, ["Top", "Bottom", "Hidden"]),
        (TabListPosition::Right, ["Top", "Bottom", "Hidden"]),
    ] {
        // 14 points draws small windows; 24 (scale 1.7) falls back to plain segments.
        for size in [14.0, 24.0] {
            let case = format!("{position:?} at {size}");
            let (_root, mut app) = app();
            app.state.app_settings.editor.appearance_source = EditorAppearanceSource::App;
            app.state.app_settings.editor.font_size = size;
            app.state.app_settings.workspace.tab_list_position = position;
            reset_settings_layout_measurements();
            let mut harness = ui_harness(egui::vec2(1000.0, 1800.0), app, styled_workspace);
            let segmented = settings_control_measurements()
                .iter()
                .any(|m| m.label == "segments.New tab button");
            assert_eq!(
                segmented,
                size > 20.0,
                "{case}: plain segments only when large"
            );
            let names = radios(&harness)
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>();
            assert_eq!(names[..4], positions, "{case}: tab position row first");
            assert_eq!(names[4..7], captions, "{case}");
            let selected = |radios: Vec<(String, bool)>| {
                radios[4..7]
                    .iter()
                    .map(|(_, selected)| *selected)
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                selected(radios(&harness)),
                [false, true, false],
                "{case}: End by default"
            );
            for (index, button) in NewTabButton::ALL.into_iter().enumerate() {
                harness
                    .get_all_by_role(egui::Role::RadioButton)
                    .nth(4 + index)
                    .unwrap()
                    .click_accesskit();
                harness.run_steps(2);
                assert_eq!(settings(&harness).new_tab_button(), button, "{case}");
                let mut expected = [false; 3];
                expected[index] = true;
                assert_eq!(selected(radios(&harness)), expected, "{case}: {button:?}");
            }
        }
    }
}

/// Every radio's name and selection state, in tree order.
fn radios(
    harness: &egui_kittest::Harness<'_, crate::app::app_state::ScratchpadApp>,
) -> Vec<(String, bool)> {
    harness
        .get_all_by_role(egui::Role::RadioButton)
        .map(|node| {
            let node = node.accesskit_node();
            (
                node.label().unwrap_or_default(),
                node.toggled() == Some(egui::accesskit::Toggled::True),
            )
        })
        .collect()
}

/// The Workspace rows in the settings page's own style.
fn styled_workspace(ui: &mut egui::Ui, app: &mut crate::app::app_state::ScratchpadApp) {
    SettingsUi::apply_appearance(ui, &app.state.app_settings);
    SettingsUi::apply_controls(ui);
    ui.set_width(880.0);
    appearance::render_workspace(ui, app);
}
