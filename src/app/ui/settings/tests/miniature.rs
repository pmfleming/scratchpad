//! The miniature choosers ("Tabs", "New tab button"): every choice's
//! caption and drawing stand out from the fill they are drawn on, selected
//! (the accent fill) or not, hovered too, in both themes and with a dark
//! custom accent.
use super::{EditorAppearanceSource, SettingsUi, app, appearance, egui, widgets};
use crate::app::app_state::ScratchpadApp;
use crate::app::app_state::test_support::ui_harness;
use crate::app::color_contrast::contrast_ratio;
use crate::app::services::settings_store::AppThemeMode;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

/// The Workspace rows in the settings page's own style, on a card.
fn styled_workspace(ui: &mut egui::Ui, app: &mut ScratchpadApp) {
    SettingsUi::apply_appearance(ui, &app.state.app_settings);
    SettingsUi::apply_controls(ui);
    ui.set_width(880.0);
    widgets::settings_card_frame(ui, |ui| appearance::render_workspace(ui, app));
}

/// What the last frame painted for one choice: the fill under it, its
/// caption's colour and its drawing's colours.
struct Painted {
    fill: egui::Color32,
    caption: egui::Color32,
    drawing: Vec<egui::Color32>,
}

fn painted(harness: &Harness<'_, ScratchpadApp>, button: egui::Rect, caption: &str) -> Painted {
    // A point of the button outside its window and caption.
    let corner = button.left_bottom() + egui::vec2(3.0, -3.0);
    let window = egui::Rect::from_center_size(
        button.center_top() + egui::vec2(0.0, 17.0),
        egui::vec2(28.0, 20.0),
    );
    let mut fill = None;
    let mut caption_color = None;
    let mut drawing = Vec::new();
    for clipped in &harness.output().shapes {
        match &clipped.shape {
            egui::Shape::Rect(rect) if window.contains_rect(rect.rect) => {
                for color in [rect.fill, rect.stroke.color] {
                    if color.a() > 0 {
                        drawing.push(color);
                    }
                }
            }
            egui::Shape::Rect(rect) if rect.rect.contains(corner) && rect.fill.a() == 255 => {
                fill = Some(rect.fill);
            }
            egui::Shape::LineSegment { points, stroke } if window.contains(points[0]) => {
                drawing.push(stroke.color);
            }
            egui::Shape::Text(text)
                if text.galley.text() == caption && button.contains(text.pos) =>
            {
                caption_color = Some(text.fallback_color);
            }
            _ => {}
        }
    }
    Painted {
        fill: fill.expect("a fill under the choice"),
        caption: caption_color.expect("the caption"),
        drawing,
    }
}

#[test]
fn every_miniature_choice_reads_against_its_fill() {
    let themes = [
        ("dark", AppThemeMode::Dark, None),
        ("light", AppThemeMode::Light, None),
        ("dark accent", AppThemeMode::Custom, Some("#3b2a8f")),
    ];
    for (theme, mode, accent) in themes {
        let (_root, mut app) = app();
        let editor = &mut app.state.app_settings.editor;
        editor.appearance_source = EditorAppearanceSource::App;
        editor.font_size = 14.0;
        editor.theme_mode = mode;
        if let Some(accent) = accent {
            editor.editor_text_highlight_color = accent.into();
            editor.editor_text_highlight_text_color = "#ffffff".into();
        }
        let mut harness = ui_harness(egui::vec2(1000.0, 1800.0), app, styled_workspace);
        let choices: Vec<_> = harness
            .get_all_by_role(egui::Role::RadioButton)
            .take(7)
            .map(|node| {
                (
                    node.accesskit_node().label().unwrap_or_default(),
                    node.rect(),
                )
            })
            .collect();
        assert_eq!(choices.len(), 7, "{theme}: two rows of miniatures");
        for (caption, button) in choices {
            for hovered in [false, true] {
                if hovered {
                    harness.hover_at(button.center());
                    harness.run_steps(2);
                }
                let label = format!("{theme}: {caption}, hovered {hovered}");
                let shown = painted(&harness, button, &caption);
                let ratio = contrast_ratio(shown.caption, shown.fill);
                let (caption, fill) = (shown.caption, shown.fill);
                assert!(
                    ratio >= 4.5,
                    "{label}: caption {ratio:.2}:1, {caption:?} on {fill:?}"
                );
                assert!(!shown.drawing.is_empty(), "{label}: a drawing");
                for color in shown.drawing {
                    let ratio = contrast_ratio(color, shown.fill);
                    assert!(ratio >= 3.0, "{label}: drawing {ratio:.2}:1");
                }
            }
        }
    }
}
