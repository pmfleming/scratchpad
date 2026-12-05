use super::model::{menu_keys, shortcut_tooltip_for_menu_label};
use crate::app::chrome::{MenuRow, menu_row_button, with_flat_row_visuals};
use crate::app::theme::text_primary;
use crate::app::ui::{panel_style, widget_ids};
use eframe::egui;
use egui_phosphor::regular::CARET_RIGHT;

pub(super) const EDITOR_CONTEXT_MENU_WIDTH: f32 = 204.0;
pub(super) const EDITOR_UNICODE_INSERT_SUBMENU_WIDTH: f32 = 380.0;
pub(super) const EDITOR_CONTEXT_ROW_HEIGHT: f32 = 28.0;
pub(super) const EDITOR_CONTEXT_CARET_WIDTH: f32 = 28.0;
pub(super) const EDITOR_UNICODE_LABEL_X: f32 = 20.0;
pub(super) const EDITOR_UNICODE_DIVIDER_X: f32 = 76.0;
pub(super) const EDITOR_UNICODE_DESCRIPTION_X: f32 = 94.0;

const EDITOR_CONTEXT_ICON_BUTTON_SIZE: egui::Vec2 = egui::vec2(38.0, 30.0);
const EDITOR_CONTEXT_RAIL_BUTTON_COUNT: f32 = 4.0;

pub(super) fn set_menu_width(ui: &mut egui::Ui, width: f32) {
    ui.set_min_width(width);
    ui.set_max_width(width);
}

pub(super) fn icon_rail_leading_space(available_width: f32, button_spacing: f32) -> f32 {
    let rail_width = EDITOR_CONTEXT_ICON_BUTTON_SIZE.x * EDITOR_CONTEXT_RAIL_BUTTON_COUNT
        + button_spacing * (EDITOR_CONTEXT_RAIL_BUTTON_COUNT - 1.0);
    ((available_width - rail_width) * 0.5).max(0.0)
}

pub(super) fn menu_action_button(
    ui: &mut egui::Ui,
    label: &str,
    icon: Option<&str>,
    enabled: bool,
) -> bool {
    let keys = menu_keys(ui.ctx(), label);
    let row = MenuRow {
        label,
        icon,
        trailing: keys.as_deref(),
        tooltip: shortcut_tooltip_for_menu_label(ui.ctx(), label),
        enabled,
    };
    menu_row_button(
        ui,
        ("editor_context.menu_action", label),
        egui::vec2(EDITOR_CONTEXT_MENU_WIDTH, EDITOR_CONTEXT_ROW_HEIGHT),
        row,
    )
}

pub(super) fn paint_context_menu_row_label(
    ui: &egui::Ui,
    rect: egui::Rect,
    icon: Option<&str>,
    label: &str,
    enabled: bool,
) {
    let keys = menu_keys(ui.ctx(), label);
    panel_style::paint_menu_row(ui, rect, icon, label, keys.as_deref(), enabled);
}

/// A menu row that opens `add_contents` as a submenu, with a caret at its
/// right edge.
pub(super) fn submenu_row(
    ui: &mut egui::Ui,
    label: &str,
    icon: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    with_flat_row_visuals(ui, |ui| {
        let button = egui::Button::new("")
            .min_size(egui::vec2(
                EDITOR_CONTEXT_MENU_WIDTH,
                EDITOR_CONTEXT_ROW_HEIGHT,
            ))
            .stroke(egui::Stroke::NONE);

        let (response, _) =
            widget_ids::surface_widget(ui, ("editor_context.submenu", label), "submenu", |ui| {
                egui::containers::menu::SubMenuButton::from_button(button)
                    .config(
                        egui::containers::menu::MenuConfig::new()
                            .style(panel_style::menu_style(ui.visuals().window_fill)),
                    )
                    .ui(ui, |ui| {
                        add_contents(ui);
                    })
            })
            .inner;

        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        let rect = response.rect;
        paint_context_menu_row_label(ui, rect, Some(icon), label, true);
        ui.painter().text(
            rect.right_center() - egui::vec2(EDITOR_CONTEXT_CARET_WIDTH * 0.5, 0.0),
            egui::Align2::CENTER_CENTER,
            CARET_RIGHT,
            egui_phosphor::font_id(egui::TextStyle::Button.resolve(ui.style()).size),
            text_primary(ui),
        );
    });
}

pub(super) fn icon_rail_button(
    ui: &mut egui::Ui,
    icon: &str,
    tooltip: &str,
    enabled: bool,
) -> egui::Response {
    with_flat_row_visuals(ui, |ui| {
        let color = if enabled {
            text_primary(ui)
        } else {
            text_primary(ui).gamma_multiply(0.45)
        };
        let button = egui::Button::new(
            egui::RichText::new(icon)
                .font(egui_phosphor::font_id(17.0))
                .color(color),
        )
        .min_size(EDITOR_CONTEXT_ICON_BUTTON_SIZE)
        .frame_when_inactive(false)
        .corner_radius(egui::CornerRadius::ZERO);

        widget_ids::surface_response(
            ui,
            ("editor_context.icon_rail", tooltip),
            widget_ids::WidgetRole::IconButton,
            |ui| ui.add_enabled(enabled, button),
        )
        .on_hover_text(tooltip)
    })
}

#[cfg(test)]
mod tests {
    use super::icon_rail_leading_space;

    #[test]
    fn icon_rail_leading_space_centers_fixed_button_rail() {
        assert_eq!(icon_rail_leading_space(200.0, 4.0), 18.0);
    }

    #[test]
    fn icon_rail_leading_space_clamps_when_menu_is_narrow() {
        assert_eq!(icon_rail_leading_space(80.0, 4.0), 0.0);
    }
}
