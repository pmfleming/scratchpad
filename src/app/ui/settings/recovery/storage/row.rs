use super::{SettingsUi, egui, format_bytes, text_muted, text_primary, widget_ids};
use crate::app::ui::settings::widgets::record_settings_control_box;
use std::sync::Arc;

pub(super) fn usage_row(ui: &mut egui::Ui, label: &str, bytes: u64, help: &str) {
    usage_row_with_marker(ui, label, bytes, help, None);
}

/// Explicit dot / label / value columns avoid add_sized's centered label
/// placement. Only labels wrap; exact formatted values keep a common right edge.
pub(super) fn usage_row_with_marker(
    ui: &mut egui::Ui,
    label: &str,
    bytes: u64,
    help: &str,
    marker: Option<egui::Color32>,
) {
    let value = format_bytes(bytes);
    let layout = |text: String, size, color, width| {
        ui.fonts_mut(|fonts| fonts.layout(text, SettingsUi::font(ui, size), color, width))
    };
    let value_galley = layout(value.clone(), 13.0, text_primary(ui), ui.available_width());
    let marker_width = if marker.is_some() { 19.0 } else { 0.0 };
    let value_width = value_galley.size().x;
    let stacked = ui.available_width() < value_width + marker_width + 150.0 * SettingsUi::scale(ui);
    let label_width = if stacked {
        ui.available_width() - marker_width
    } else {
        ui.available_width() - marker_width - value_width - 12.0
    }
    .max(1.0);
    let label_galley = layout(label.to_owned(), 12.5, text_muted(ui), label_width);
    let (label_size, value_size) = (label_galley.size(), value_galley.size());
    let height = if stacked {
        label_size.y + value_size.y + 6.0
    } else {
        24.0_f32.max(label_size.y).max(value_size.y)
    };
    let row = widget_ids::allocate_exact_rect(ui, egui::vec2(ui.available_width(), height));
    if let Some(color) = marker {
        paint_marker(ui, row, color, label, help);
    }
    let (label_rect, value_rect) = place(row, stacked, marker_width, (label_size, value_size));
    paint_label(ui, label_rect, label_galley, (label, "label"), label, help);
    let value_help = format!("{bytes} bytes\n{help}");
    paint_label(
        ui,
        value_rect,
        value_galley,
        (label, "value"),
        &value,
        &value_help,
    );
    record_settings_control_box(format!("usage.label.{label}"), label_rect);
    record_settings_control_box(format!("usage.value.{label}"), value_rect);
}

fn paint_marker(ui: &egui::Ui, row: egui::Rect, color: egui::Color32, label: &str, help: &str) {
    let rect = egui::Rect::from_center_size(
        egui::pos2(row.left() + 5.0, row.center().y),
        egui::Vec2::splat(10.0),
    );
    ui.painter().circle_filled(rect.center(), 5.0, color);
    record_settings_control_box(format!("legend.marker.{label}"), rect);
    widget_ids::interact(
        ui,
        rect,
        widget_ids::local(ui, ("storage.marker", label)),
        egui::Sense::hover(),
        "storage_marker",
    )
    .on_hover_text(help);
}

/// The label's and the value's rectangles: stacked, or side by side and centred.
fn place(
    row: egui::Rect,
    stacked: bool,
    marker_width: f32,
    (label, value): (egui::Vec2, egui::Vec2),
) -> (egui::Rect, egui::Rect) {
    let (label_top, value_top) = if stacked {
        (row.top(), row.bottom() - value.y)
    } else {
        (
            row.center().y - label.y / 2.0,
            row.center().y - value.y / 2.0,
        )
    };
    (
        egui::Rect::from_min_size(egui::pos2(row.left() + marker_width, label_top), label),
        egui::Rect::from_min_size(egui::pos2(row.right() - value.x, value_top), value),
    )
}

fn paint_label(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    galley: Arc<egui::Galley>,
    key: (&str, &str),
    text: &str,
    help: &str,
) {
    ui.painter().galley(rect.min, galley, text_primary(ui));
    let response = widget_ids::interact(
        ui,
        rect,
        widget_ids::local(ui, ("storage.text", key)),
        egui::Sense::hover(),
        "storage_text",
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), text));
    response.on_hover_text(help);
}
