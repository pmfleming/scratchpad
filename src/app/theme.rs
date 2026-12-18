use eframe::egui::{self, Color32, Vec2};

pub const HEADER_BG: Color32 = Color32::from_rgb(24, 27, 33);
pub const TAB_ACTIVE_BG: Color32 = Color32::from_rgb(48, 54, 64);
pub const TAB_HOVER_BG: Color32 = Color32::from_rgb(43, 49, 58);
pub const TAB_SELECTED_BG: Color32 = Color32::from_rgb(34, 43, 59);
pub const TAB_SELECTED_ACCENT: Color32 = Color32::from_rgb(104, 154, 232);
pub const ACTION_BG: Color32 = Color32::from_rgb(38, 43, 50);
pub const ACTION_HOVER_BG: Color32 = Color32::from_rgb(52, 58, 68);
pub const CLOSE_HOVER_BG: Color32 = Color32::from_rgb(164, 58, 58);
pub const BORDER: Color32 = Color32::from_rgb(59, 66, 76);
pub const TEXT_PRIMARY: Color32 = Color32::WHITE;
// Opaque secondary colors keep the hierarchy predictable on every surface.
// Full RGB with a reduced premultiplied alpha would brighten dark backgrounds.
pub const TEXT_MUTED: Color32 = Color32::from_rgb(160, 173, 181);
pub const DIFF_ADD: Color32 = Color32::from_rgb(140, 200, 150);
pub const DIFF_DEL: Color32 = Color32::from_rgb(229, 147, 147);
const DIFF_ADD_LIGHT: Color32 = Color32::from_rgb(47, 122, 62);
const DIFF_DEL_LIGHT: Color32 = Color32::from_rgb(176, 65, 62);
const HEADER_BG_LIGHT: Color32 = Color32::from_rgb(240, 243, 248);
const TAB_ACTIVE_BG_LIGHT: Color32 = Color32::from_rgb(255, 255, 255);
const TAB_HOVER_BG_LIGHT: Color32 = Color32::from_rgb(226, 232, 240);
const TAB_SELECTED_BG_LIGHT: Color32 = Color32::from_rgb(219, 231, 248);
const TAB_SELECTED_ACCENT_LIGHT: Color32 = Color32::from_rgb(67, 118, 205);
const ACTION_BG_LIGHT: Color32 = Color32::from_rgb(230, 236, 244);
const ACTION_HOVER_BG_LIGHT: Color32 = Color32::from_rgb(213, 222, 234);
const BORDER_LIGHT: Color32 = Color32::from_rgb(184, 194, 208);
const TEXT_PRIMARY_LIGHT: Color32 = Color32::from_rgb(28, 35, 45);
const TEXT_MUTED_LIGHT: Color32 = Color32::from_rgb(89, 99, 111);

fn theme_color(dark_mode: bool, dark: Color32, light: Color32) -> Color32 {
    if dark_mode { dark } else { light }
}

fn ui_theme_color(ui: &egui::Ui, dark: Color32, light: Color32) -> Color32 {
    theme_color(ui.visuals().dark_mode, dark, light)
}

#[must_use]
pub fn header_bg(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, HEADER_BG, HEADER_BG_LIGHT)
}

#[must_use]
pub fn tab_active_bg(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, TAB_ACTIVE_BG, TAB_ACTIVE_BG_LIGHT)
}

#[must_use]
pub fn tab_hover_bg(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, TAB_HOVER_BG, TAB_HOVER_BG_LIGHT)
}

#[must_use]
pub fn tab_selected_bg(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, TAB_SELECTED_BG, TAB_SELECTED_BG_LIGHT)
}

#[must_use]
pub fn tab_selected_accent(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, TAB_SELECTED_ACCENT, TAB_SELECTED_ACCENT_LIGHT)
}

#[must_use]
pub fn action_bg(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, ACTION_BG, ACTION_BG_LIGHT)
}

#[must_use]
pub fn action_hover_bg(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, ACTION_HOVER_BG, ACTION_HOVER_BG_LIGHT)
}

#[must_use]
pub fn border(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, BORDER, BORDER_LIGHT)
}

#[must_use]
pub fn text_primary(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, TEXT_PRIMARY, TEXT_PRIMARY_LIGHT)
}

#[must_use]
pub fn text_muted(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, TEXT_MUTED, TEXT_MUTED_LIGHT)
}

#[must_use]
pub fn diff_add(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, DIFF_ADD, DIFF_ADD_LIGHT)
}

#[must_use]
pub fn diff_del(ui: &egui::Ui) -> Color32 {
    ui_theme_color(ui, DIFF_DEL, DIFF_DEL_LIGHT)
}

#[must_use]
pub fn tab_active_bg_for_visuals(visuals: &egui::Visuals) -> Color32 {
    theme_color(visuals.dark_mode, TAB_ACTIVE_BG, TAB_ACTIVE_BG_LIGHT)
}

#[must_use]
pub fn border_for_visuals(visuals: &egui::Visuals) -> Color32 {
    theme_color(visuals.dark_mode, BORDER, BORDER_LIGHT)
}

#[must_use]
pub fn tab_selected_bg_for_visuals(visuals: &egui::Visuals) -> Color32 {
    theme_color(visuals.dark_mode, TAB_SELECTED_BG, TAB_SELECTED_BG_LIGHT)
}

#[must_use]
pub fn text_primary_for_visuals(visuals: &egui::Visuals) -> Color32 {
    theme_color(visuals.dark_mode, TEXT_PRIMARY, TEXT_PRIMARY_LIGHT)
}

pub const HEADER_CONTROL_HEIGHT: f32 = 30.0;
pub const HEADER_VERTICAL_PADDING: f32 = 2.0;
pub const BUTTON_SIZE: Vec2 = Vec2::new(30.0, HEADER_CONTROL_HEIGHT);
pub const CAPTION_BUTTON_SIZE: Vec2 = Vec2::new(36.0, HEADER_CONTROL_HEIGHT);
pub const CAPTION_BUTTON_SPACING: f32 = 0.0;
pub const CAPTION_TRAILING_PADDING: f32 = 0.0;
pub const HEADER_LEFT_PADDING: f32 = 8.0;
pub const HEADER_RIGHT_PADDING: f32 = 0.0;
pub const HEADER_HEIGHT: f32 = HEADER_CONTROL_HEIGHT + HEADER_VERTICAL_PADDING * 2.0;
pub const TAB_HEIGHT: f32 = HEADER_CONTROL_HEIGHT;
pub const TAB_BUTTON_WIDTH: f32 = 140.0;
pub const TAB_LIST_SCROLLBAR_GUTTER: f32 = 8.0;

/// Flat button surfaces, retaining hover fills and a keyboard-focus outline.
pub(crate) fn flatten_buttons(visuals: &mut egui::Visuals) {
    visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::ZERO;
        widget.bg_stroke = egui::Stroke::NONE;
    }
    visuals.widgets.active.corner_radius = egui::CornerRadius::ZERO;
}

#[must_use]
pub fn tab_list_scroll_style() -> egui::style::ScrollStyle {
    let mut style = egui::style::ScrollStyle::floating();
    style.floating_allocated_width = TAB_LIST_SCROLLBAR_GUTTER;
    style
}

#[cfg(test)]
mod tests {
    use super::{
        Color32, HEADER_BG, HEADER_BG_LIGHT, TEXT_MUTED, TEXT_MUTED_LIGHT, TEXT_PRIMARY,
        TEXT_PRIMARY_LIGHT,
    };

    fn luminance(color: Color32) -> f32 {
        let linear = |channel: u8| {
            let value = f32::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    }

    #[test]
    fn secondary_text_is_readable_but_quieter_than_primary_in_both_themes() {
        for (primary, secondary, backgrounds) in [
            (
                TEXT_PRIMARY,
                TEXT_MUTED,
                [HEADER_BG, Color32::from_rgb(25, 29, 32)],
            ),
            (
                TEXT_PRIMARY_LIGHT,
                TEXT_MUTED_LIGHT,
                [HEADER_BG_LIGHT, Color32::from_rgb(250, 251, 252)],
            ),
        ] {
            assert_eq!(secondary.a(), 255);
            for background in backgrounds {
                let contrast = |text| {
                    let a = luminance(text);
                    let b = luminance(background);
                    (a.max(b) + 0.05) / (a.min(b) + 0.05)
                };
                assert!(contrast(secondary) >= 4.5);
                assert!(contrast(primary) > contrast(secondary));
            }
        }
    }
}
