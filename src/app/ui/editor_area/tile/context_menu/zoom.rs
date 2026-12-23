use super::widgets::{button_row, row_button};
use crate::app::{
    app_state::{
        ScratchpadApp,
        workspace::zoom::{self, ZoomChange},
    },
    domain::{
        ViewId,
        view::{MAX_ZOOM_FACTOR, MIN_ZOOM_FACTOR},
    },
    shortcut_keymap::ShortcutAction,
    shortcut_tooltips,
};
use eframe::egui;
use egui_phosphor::{ARROW_COUNTER_CLOCKWISE, MAGNIFYING_GLASS, MINUS, PLUS};

pub(super) fn render(ui: &mut egui::Ui, app: &mut ScratchpadApp, view_id: ViewId) {
    let Some(view) = app
        .tab_manager
        .tabs
        .as_slice()
        .iter()
        .find_map(|tab| tab.layout.view(view_id))
    else {
        return;
    };
    let factor = view.zoom_factor();
    let label = view.zoom_label();
    button_row(ui, (MAGNIFYING_GLASS, "Zoom"), &label, 3, |ui| {
        for (icon, label, shortcut, change, enabled) in [
            (
                MINUS,
                "Zoom out",
                ShortcutAction::DecreaseFontSize,
                ZoomChange::Out,
                factor > MIN_ZOOM_FACTOR,
            ),
            (
                PLUS,
                "Zoom in",
                ShortcutAction::IncreaseFontSize,
                ZoomChange::In,
                factor < MAX_ZOOM_FACTOR,
            ),
            (
                ARROW_COUNTER_CLOCKWISE,
                "Reset zoom",
                ShortcutAction::ResetZoom,
                ZoomChange::Reset,
                factor != 1.0,
            ),
        ] {
            let tooltip = shortcut_tooltips::action(ui.ctx(), shortcut, label);
            let key = ("editor_context.zoom", view_id, label);
            if row_button(ui, key, icon, label, &tooltip, enabled)
                && zoom::apply(app, view_id, change)
            {
                // Intentionally keep the popup open for repeated adjustments.
                ui.ctx().request_repaint();
            }
        }
    });
}

#[cfg(test)]
mod tests;
