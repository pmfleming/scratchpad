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

/// The Workspace rows in theme `mode`, with `accent` as the highlight
/// colour (white text on it) when given.
fn workspace(
    mode: AppThemeMode,
    accent: Option<&str>,
) -> (tempfile::TempDir, Harness<'static, ScratchpadApp>) {
    let (root, mut app) = app();
    let editor = &mut app.state.app_settings.editor;
    editor.appearance_source = EditorAppearanceSource::App;
    editor.font_size = 14.0;
    editor.theme_mode = mode;
    if let Some(accent) = accent {
        editor.editor_text_highlight_color = accent.into();
        editor.editor_text_highlight_text_color = "#ffffff".into();
    }
    let harness = ui_harness(egui::vec2(1000.0, 1800.0), app, styled_workspace);
    (root, harness)
}

/// One painted part of a choice.
enum Part {
    /// An opaque fill under a point of the button outside its window.
    Fill(egui::Color32),
    Caption(egui::Color32),
    /// A stroke or fill of the drawing in its window.
    Drawing(egui::Color32),
}

/// The part of the choice in `button` that `shape` paints, if any.
fn part(shape: &egui::Shape, button: egui::Rect, caption: &str) -> Option<Part> {
    let corner = button.left_bottom() + egui::vec2(3.0, -3.0);
    let window = egui::Rect::from_center_size(
        button.center_top() + egui::vec2(0.0, 17.0),
        egui::vec2(28.0, 20.0),
    );
    match shape {
        egui::Shape::Rect(rect) if window.contains_rect(rect.rect) => {
            [rect.fill, rect.stroke.color]
                .into_iter()
                .find(|color| color.a() > 0)
                .map(Part::Drawing)
        }
        egui::Shape::Rect(rect) if rect.rect.contains(corner) && rect.fill.a() == 255 => {
            Some(Part::Fill(rect.fill))
        }
        egui::Shape::LineSegment { points, stroke } if window.contains(points[0]) => {
            Some(Part::Drawing(stroke.color))
        }
        egui::Shape::Text(text) if text.galley.text() == caption && button.contains(text.pos) => {
            Some(Part::Caption(text.fallback_color))
        }
        _ => None,
    }
}

/// Asserts the caption has 4.5:1 and the drawing 3:1 against the fill the
/// last frame painted under the choice in `button` (the last one painted).
fn assert_reads(
    harness: &Harness<'_, ScratchpadApp>,
    button: egui::Rect,
    caption: &str,
    label: &str,
) {
    let parts: Vec<Part> = harness
        .output()
        .shapes
        .iter()
        .filter_map(|clipped| part(&clipped.shape, button, caption))
        .collect();
    let fill = parts.iter().rev().find_map(|part| match part {
        Part::Fill(color) => Some(*color),
        _ => None,
    });
    let fill = fill.unwrap_or_else(|| panic!("{label}: a fill"));
    let mut drawn = 0;
    for part in parts {
        let (minimum, color, what) = match part {
            Part::Fill(_) => continue,
            Part::Caption(color) => (4.5, color, "caption"),
            Part::Drawing(color) => (3.0, color, "drawing"),
        };
        drawn += usize::from(what == "drawing");
        let ratio = contrast_ratio(color, fill);
        assert!(
            ratio >= minimum,
            "{label}: {what} {ratio:.2}:1, {color:?} on {fill:?}"
        );
    }
    assert!(drawn > 0, "{label}: a drawing");
}

#[test]
fn every_miniature_choice_reads_against_its_fill() {
    let themes = [
        ("dark", AppThemeMode::Dark, None),
        ("light", AppThemeMode::Light, None),
        ("dark accent", AppThemeMode::Custom, Some("#3b2a8f")),
    ];
    for (theme, mode, accent) in themes {
        let (_root, mut harness) = workspace(mode, accent);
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
            assert_reads(&harness, button, &caption, &format!("{theme}: {caption}"));
            harness.hover_at(button.center());
            harness.run_steps(2);
            let label = format!("{theme}: {caption}, hovered");
            assert_reads(&harness, button, &caption, &label);
        }
    }
}
