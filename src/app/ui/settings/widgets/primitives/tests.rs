use super::{SettingsUi, egui, toggle_switch};
use crate::app::app_state::test_support::{Painted, apply_test_theme};
use crate::app::services::settings_store::{AppSettings, AppThemeMode, EditorAppearanceSource};
use egui_kittest::{Harness, kittest::Queryable};

/// The switch's value, whether it is enabled, and the accent it was
/// painted with.
type SwitchState = (bool, bool, egui::Color32);

/// Custom app colours on a dark or light background.
fn custom_settings(dark: bool) -> AppSettings {
    let mut settings = AppSettings::default();
    settings.editor.appearance_source = EditorAppearanceSource::App;
    settings.editor.theme_mode = AppThemeMode::Custom;
    settings.editor.editor_background_color = if dark { "#15181d" } else { "#ffffff" }.into();
    settings
}

/// A switch, `on` at first and enabled, between a Before and an After
/// button, in dark or light visuals and, when `custom`, custom colours.
fn switch_harness(dark: bool, on: bool, custom: bool) -> Harness<'static, SwitchState> {
    let settings = custom.then(|| custom_settings(dark));
    Harness::builder()
        .with_size(egui::vec2(400.0, 220.0))
        .with_context_setup(move |ctx| apply_test_theme(ctx, dark))
        .build_ui_state(
            move |ui, state: &mut SwitchState| {
                if let Some(settings) = &settings {
                    SettingsUi::apply_appearance(ui, settings);
                }
                SettingsUi::apply_typography(ui);
                SettingsUi::apply_controls(ui);
                state.2 = SettingsUi::accent(ui);
                let _ = ui.button("Before");
                ui.add_enabled_ui(state.1, |ui| {
                    ui.name_inputs("Example switch", |ui| {
                        // A bounded row avoids inheriting the full remaining page height.
                        ui.allocate_ui(egui::vec2(100.0, 36.0), |ui| {
                            toggle_switch(ui, "example", &mut state.0);
                        });
                    });
                });
                let _ = ui.button("After");
            },
            (on, true, egui::Color32::TRANSPARENT),
        )
}

/// Presses `key` and settles two frames.
fn press(harness: &mut Harness<'_, SwitchState>, key: egui::Key) {
    harness.key_press(key);
    harness.run_steps(2);
}

#[test]
fn keyboard_focus_is_painted_for_on_and_off_switches_in_both_themes() {
    for dark in [true, false] {
        for (initial, custom) in [(true, false), (false, false), (true, true), (false, true)] {
            let context = format!("custom={custom}, dark={dark}, on={initial}");
            let mut harness = switch_harness(dark, initial, custom);
            harness.run();
            let accent = harness.state().2;
            if initial {
                let painted = Painted::of(&harness.output().shapes);
                let thumb = painted.circles.first().expect("Switch thumb").fill;
                let message = "Thumb must contrast with its accent track";
                assert_ne!(thumb, accent, "{message}, {context}");
            }
            let target = harness.get_by_role(egui::Role::Switch).rect();
            assert!(target.height() >= 36.0, "{context}");
            let ring = egui::Rect::from_center_size(target.center(), egui::vec2(42.0, 22.0));
            let ring = ring.expand(3.0);
            let ring_shown = |harness: &Harness<'_, SwitchState>| {
                let painted = Painted::of(&harness.output().shapes);
                painted.any_rect(|rect| {
                    rect.rect == ring && rect.stroke == egui::Stroke::new(2.0, accent)
                })
            };
            assert!(!ring_shown(&harness), "{context}");
            harness.get_by_label("Before").focus();
            harness.run_steps(2);
            press(&mut harness, egui::Key::Tab);
            assert!(harness.get_by_role(egui::Role::Switch).is_focused());
            assert!(ring_shown(&harness), "{context}");
            assert_eq!(harness.state().0, initial, "focus must not toggle");
            press(&mut harness, egui::Key::Space);
            assert_eq!(harness.state().0, !initial, "{context}");
            assert!(ring_shown(&harness), "{context}");
            press(&mut harness, egui::Key::Tab);
            assert!(harness.get_by_label("After").is_focused());
            assert!(!ring_shown(&harness), "{context}");
            harness.state_mut().1 = false;
            harness.run_steps(2);
            harness.get_by_role(egui::Role::Switch).focus();
            press(&mut harness, egui::Key::Space);
            assert_eq!(harness.state().0, !initial, "{context}");
            assert!(!ring_shown(&harness), "{context}");
        }
    }
}
