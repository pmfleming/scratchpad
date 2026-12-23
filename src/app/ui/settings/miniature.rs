//! Rows of choices drawn as small pictures, such as where the tab list sits.
use super::{
    SettingsUi, egui, tab_pictures,
    widgets::{choice_text_color, inner_select_row, segmented_row},
};

const CHOICE_SIZE: egui::Vec2 = egui::vec2(62.0, 54.0);
const CHOICE_GAP: f32 = 4.0;

/// What the choices of a row are drawn on.
#[derive(Clone, Copy)]
pub(super) enum Canvas {
    /// A small outlined window, for a place in the window.
    Window,
    /// A strip without an outline, for a place in the tab list.
    Strip,
}

/// A radio row whose choices each show a small picture that `paint` draws
/// into (the canvas' rect, the drawing's colour, the choice). Large UI scales
/// and narrow lanes use a segmented row with the same captions. Returns
/// the choice clicked this frame.
pub(super) fn miniature_row<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    label: &str,
    canvas: Canvas,
    selected: T,
    choices: &[(T, &'static str)],
    paint: impl Fn(&egui::Painter, egui::Rect, egui::Color32, T),
) -> Option<T> {
    let count = choices.len() as f32;
    let width = count * CHOICE_SIZE.x + (count - 1.0) * CHOICE_GAP;
    let available = ui.available_width().min(SettingsUi::column_width(ui));
    if SettingsUi::scale(ui) > 1.3 || width > available {
        let mut value = selected;
        return segmented_row(ui, label, &mut value, choices).then_some(value);
    }
    let mut clicked = None;
    inner_select_row(ui, label, None, |ui| {
        super::widget_ids::rect_scope_with_layout(
            ui,
            choices_rect(ui.max_rect(), width),
            ("miniature_choices", label),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = CHOICE_GAP;
                for &(value, caption) in choices {
                    let paint = |painter: &egui::Painter, area, color| {
                        paint(painter, area, color, value);
                    };
                    if choice(ui, caption, canvas, value == selected, paint) {
                        clicked = Some(value);
                    }
                }
                #[cfg(test)]
                super::widgets::record_settings_control_box(
                    format!("miniatures.{label}"),
                    ui.min_rect(),
                );
            },
        );
    });
    clicked
}

/// Align the miniature choices with the right edge of the control lane.
fn choices_rect(lane: egui::Rect, width: f32) -> egui::Rect {
    egui::Rect::from_min_max(egui::pos2(lane.right() - width, lane.top()), lane.max)
}

fn choice(
    ui: &mut egui::Ui,
    caption: &str,
    canvas: Canvas,
    selected: bool,
    paint: impl FnOnce(&egui::Painter, egui::Rect, egui::Color32),
) -> bool {
    let response = ui.add_sized(CHOICE_SIZE, egui::Button::new("").selected(selected));
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, caption)
    });
    let size = match canvas {
        Canvas::Window => egui::vec2(28.0, 20.0),
        Canvas::Strip => tab_pictures::STRIP,
    };
    let center = response.rect.center_top() + egui::vec2(0.0, 17.0);
    let area = egui::Rect::from_center_size(center, size);
    // On the accent fill of the selected choice, the colour the other
    // selected segments use for their text; elsewhere the muted text colour.
    let color = if selected {
        choice_text_color(ui, true)
    } else {
        super::text_muted(ui)
    };
    let painter = ui.painter();
    if matches!(canvas, Canvas::Window) {
        let stroke = egui::Stroke::new(1.0, color);
        painter.rect_stroke(area, 3.0, stroke, egui::StrokeKind::Inside);
    }
    paint(painter, area, color);
    painter.text(
        response.rect.center_bottom() - egui::vec2(0.0, 5.0),
        egui::Align2::CENTER_BOTTOM,
        caption,
        SettingsUi::font(ui, 12.0),
        choice_text_color(ui, selected),
    );
    response.clicked()
}
