use super::model::{menu_keys, shortcut_tooltip_for_menu_label};
use crate::app::chrome::{MenuRow, menu_row_button, with_flat_row_visuals};
use crate::app::shortcut_tooltips;
use crate::app::theme;
use crate::app::theme::text_primary;
use crate::app::ui::{tile_header::ClosingLook, widget_ids};
use eframe::egui;
use egui_phosphor::CARET_RIGHT;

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
        spoken: None,
        icon: icon.map(Into::into),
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

/// The row that closes what `look` describes.
pub(super) fn close_row(ui: &mut egui::Ui, look: &ClosingLook) -> bool {
    let shortcut = look.shortcut();
    let keys = shortcut_tooltips::keys(ui.ctx(), shortcut);
    let row = MenuRow {
        label: "Close",
        spoken: Some(&look.description),
        icon: Some(look.menu_icon()),
        trailing: keys.as_deref(),
        tooltip: Some(shortcut_tooltips::action(
            ui.ctx(),
            shortcut,
            &look.description,
        )),
        enabled: true,
    };
    let size = egui::vec2(EDITOR_CONTEXT_MENU_WIDTH, EDITOR_CONTEXT_ROW_HEIGHT);
    menu_row_button(ui, "editor_context.close", size, row)
}

/// Width of one button of `button_row`, and the space between two.
const ROW_BUTTON_WIDTH: f32 = 28.0;
const ROW_BUTTON_GAP: f32 = 4.0;
/// So that the text starts where the labels of the other rows do.
const ROW_ICON_WIDTH: f32 = 32.0;

/// A menu row with `buttons` small buttons at its end: its icon (named
/// `name`), `text`, then what `add_buttons` adds with `row_button`.
pub(super) fn button_row(
    ui: &mut egui::Ui,
    (icon, name): (&str, &str),
    text: &str,
    buttons: usize,
    add_buttons: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = ROW_BUTTON_GAP;
        ui.add_sized(
            egui::vec2(ROW_ICON_WIDTH, EDITOR_CONTEXT_ROW_HEIGHT),
            egui::Label::new(egui::RichText::new(icon).font(egui_phosphor::font_id(16.0))),
        )
        .accessible_name(name)
        .on_hover_text(name);
        let used = buttons as f32 * (ROW_BUTTON_WIDTH + ROW_BUTTON_GAP);
        let text_size = egui::vec2(
            EDITOR_CONTEXT_MENU_WIDTH - used - ROW_ICON_WIDTH - ROW_BUTTON_GAP,
            EDITOR_CONTEXT_ROW_HEIGHT,
        );
        let left = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(text_size, left, |ui| {
            ui.set_min_size(text_size);
            ui.colored_label(text_primary(ui), text);
        });
        add_buttons(ui);
    });
}

/// One button of a `button_row`.
pub(super) fn row_button(
    ui: &mut egui::Ui,
    key: impl std::hash::Hash,
    icon: &str,
    label: &str,
    tooltip: &str,
    enabled: bool,
) -> bool {
    let response =
        widget_ids::surface_response(ui, key, widget_ids::WidgetRole::IconButton, |ui| {
            let icon = egui::RichText::new(icon).font(egui_phosphor::font_id(16.0));
            let size = egui::vec2(ROW_BUTTON_WIDTH, EDITOR_CONTEXT_ROW_HEIGHT);
            ui.add_enabled(enabled, egui::Button::new(icon).min_size(size))
                .accessible_name(label)
        });
    let clicked = response.clicked();
    response
        .on_hover_text(tooltip)
        .on_disabled_hover_text(tooltip);
    clicked
}

pub(super) fn paint_context_menu_row_label(
    ui: &egui::Ui,
    rect: egui::Rect,
    icon: Option<&str>,
    label: &str,
    enabled: bool,
) {
    let keys = menu_keys(ui.ctx(), label);
    theme::paint_menu_row(
        ui,
        rect,
        icon.map(Into::into),
        label,
        keys.as_deref(),
        enabled,
    );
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
                            .style(theme::menu_style(ui.visuals().window_fill)),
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
