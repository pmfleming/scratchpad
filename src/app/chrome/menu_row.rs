use crate::app::theme;
use crate::app::ui::{line_icon::MenuIcon, visuals::with_visual_overrides, widget_ids};
use eframe::egui;
use std::hash::Hash;

/// Contents of a flat context-menu action row.
pub(crate) struct MenuRow<'a> {
    pub(crate) label: &'a str,
    /// What a screen reader says, when that is more than the label.
    pub(crate) spoken: Option<&'a str>,
    pub(crate) icon: Option<MenuIcon<'a>>,
    /// Right-aligned shortcut keys or current value.
    pub(crate) trailing: Option<&'a str>,
    pub(crate) tooltip: Option<String>,
    pub(crate) enabled: bool,
}

/// Renders a full-width menu action row and reports whether it was clicked.
pub(crate) fn menu_row_button(
    ui: &mut egui::Ui,
    surface_key: impl Hash,
    size: egui::Vec2,
    row: MenuRow<'_>,
) -> bool {
    with_flat_row_visuals(ui, |ui| {
        let response = widget_ids::surface_response(
            ui,
            surface_key,
            widget_ids::WidgetRole::ActionButton,
            |ui| {
                ui.add_enabled(
                    row.enabled,
                    egui::Button::new("")
                        .min_size(size)
                        .stroke(egui::Stroke::NONE),
                )
            },
        );
        let spoken = row.spoken.unwrap_or(row.label);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, row.enabled, spoken));
        theme::paint_menu_row(
            ui,
            response.rect,
            row.icon,
            row.label,
            row.trailing,
            row.enabled,
        );
        let clicked = response.clicked();
        if let Some(tooltip) = row.tooltip {
            response.on_hover_text(tooltip);
        }
        clicked
    })
}

/// Runs `add_contents` with transparent rows that highlight on hover.
pub(crate) fn with_flat_row_visuals<R>(
    ui: &mut egui::Ui,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    with_visual_overrides(ui, theme::flat_rows, add_contents)
}
