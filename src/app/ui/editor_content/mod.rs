pub(crate) mod extent;
pub(crate) mod gutter;
pub mod native_editor;
mod reading_width;

use crate::app::domain::{BufferState, EditorViewState};
use crate::app::ui::scrolling::DisplaySnapshot;
use crate::app::ui::widget_ids;
use eframe::egui;

use gutter::{GutterStyle, paint_line_numbers, render_line_number_gutter};
pub use native_editor::{CursorRange, EditorHighlightStyle, build_layouter};
pub(crate) use native_editor::{
    LineWindow, MarkdownLayout, StillRows, StillView, TextEditOptions, editor_row_height,
    forget_table_widths, holds_column, render_editor_text_edit,
};

pub(crate) struct EditorContentOutcome {
    pub(crate) changed: bool,
    pub(crate) focused: bool,
    pub(crate) interaction_response: Option<egui::Response>,
    /// With word wrap on, a grid table made the editor wider than the pane.
    pub(crate) wider_than_pane: bool,
}

pub(crate) struct EditorContentStyle<'a> {
    pub(crate) editor_gutter: u8,
    pub(crate) viewport: Option<egui::Rect>,
    pub(crate) previous_snapshot: Option<&'a DisplaySnapshot>,
    pub(crate) gutter_snapshot: Option<&'a DisplaySnapshot>,
    pub(crate) text_edit: TextEditOptions<'a>,
    pub(crate) background_color: egui::Color32,
}

pub(crate) fn render_editor_content(
    ui: &mut egui::Ui,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    style: EditorContentStyle<'_>,
) -> EditorContentOutcome {
    let gutter = i8::try_from(style.editor_gutter).unwrap_or(i8::MAX);
    let content_rect = ui.available_rect_before_wrap();
    let column = (view.look.reading_width() && style.text_edit.word_wrap)
        .then(|| reading_width::column_width(ui, style.text_edit.editor_font_id));
    widget_ids::rect_scope(ui, content_rect, "editor_content", |ui| {
        egui::Frame::NONE
            .fill(style.background_color)
            .inner_margin(editor_content_margin(gutter, view.look.line_numbers()))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;

                ui.horizontal_top(|ui| {
                    let before = style.gutter_snapshot.or(style.previous_snapshot);
                    let gutter_style = GutterStyle {
                        font_id: style.text_edit.editor_font_id,
                        text_color: style.text_edit.text_color,
                        background_color: style.background_color,
                    };
                    if let Some((column, viewport)) = column.zip(style.viewport) {
                        let numbers = view
                            .look
                            .line_numbers()
                            .then(|| gutter::width(ui, buffer, before, gutter_style));
                        let text = ui.cursor().left() - content_rect.left();
                        let place = reading_width::text_left(viewport.width(), column);
                        ui.add_space((place - text - numbers.unwrap_or(0.0)).max(0.0));
                    }
                    let gutter = view.look.line_numbers().then(|| {
                        let gutter = render_line_number_gutter(ui, buffer, before, gutter_style);
                        ui.separator();
                        gutter
                    });
                    let content = ContentLane {
                        left: content_rect.left(),
                        column,
                    };
                    let outcome = render_editor_body(ui, buffer, view, &style, content);
                    // A pass that is drawn again shows no numbers.
                    let gutter = gutter.filter(|_| !ui.ctx().will_discard());
                    if let Some(gutter) = gutter {
                        paint_line_numbers(
                            ui,
                            gutter,
                            buffer.line_count(),
                            view.layout_cache.line_numbers(),
                            style.viewport,
                            view.latest_display_snapshot.as_ref().or(before),
                            gutter_style,
                        );
                    }
                    outcome
                })
                .inner
            })
            .inner
            .into()
    })
    .inner
}

fn editor_content_margin(gutter: i8, show_line_numbers: bool) -> egui::Margin {
    egui::Margin {
        // Keep a zero-width gutter from placing the cursor directly on the
        // viewport clip edge, where its centered stroke would disappear.
        left: if show_line_numbers { 0 } else { gutter.max(1) },
        right: gutter,
        top: gutter,
        bottom: gutter,
    }
}

/// The room above and below the text in the scroll content.
pub(crate) fn vertical_padding(editor_gutter: u8) -> f32 {
    let gutter = i8::try_from(editor_gutter).unwrap_or(i8::MAX);
    editor_content_margin(gutter, false).sum().y
}

/// Where a view's text goes in its scroll content.
#[derive(Clone, Copy)]
struct ContentLane {
    /// The screen x of the content's left edge; it moves with the sideways
    /// scroll offset.
    left: f32,
    /// The widest the text gets, at reading width.
    column: Option<f32>,
}

fn render_editor_body(
    ui: &mut egui::Ui,
    buffer: &mut BufferState,
    view: &mut EditorViewState,
    style: &EditorContentStyle<'_>,
    lane: ContentLane,
) -> native_editor::EditorWidgetOutcome {
    let body_rect = ui.available_rect_before_wrap();
    let mut text_edit = style.text_edit;
    text_edit.content_x_offset = body_rect.left() - lane.left;
    let mut viewport = body_viewport(style.viewport, lane.left, body_rect);
    if let Some((viewport, column)) = viewport.as_mut().zip(lane.column) {
        text_edit.pointer_x = style.viewport.map(|pane| {
            let width = pane.width();
            egui::Rangef::new(lane.left, lane.left + width)
        });
        viewport.max.x = viewport.max.x.min(viewport.min.x + column);
    }
    render_editor_text_edit(ui, buffer, view, text_edit, viewport)
}

/// The text lane: the pane's width less what precedes the body in the
/// content (the gutter and padding). It is measured from the content's own
/// left edge, not from what is visible, so scrolling sideways (which moves
/// the gutter out of view) never changes the lane's width, and with it the
/// wrap width.
fn body_viewport(
    viewport: Option<egui::Rect>,
    content_left: f32,
    body_rect: egui::Rect,
) -> Option<egui::Rect> {
    viewport.map(|viewport| {
        let viewport_width = viewport.width().max(0.0);
        let viewport_height = viewport.height().max(0.0);
        let leading_content_width = (body_rect.left() - content_left).clamp(0.0, viewport_width);
        let body_width = (viewport_width - leading_content_width).max(1.0);
        egui::Rect::from_min_size(viewport.min, egui::vec2(body_width, viewport_height))
    })
}

impl From<native_editor::EditorWidgetOutcome> for EditorContentOutcome {
    fn from(outcome: native_editor::EditorWidgetOutcome) -> Self {
        Self {
            changed: outcome.changed,
            focused: outcome.focused,
            interaction_response: Some(outcome.response),
            wider_than_pane: outcome.wider_than_pane,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{body_viewport, editor_content_margin};
    use eframe::egui;

    #[test]
    fn content_margin_does_not_pad_before_visible_line_numbers() {
        let margin = editor_content_margin(32, true);

        assert_eq!(margin.left, 0);
        assert_eq!(margin.right, 32);
        assert_eq!(margin.top, 32);
        assert_eq!(margin.bottom, 32);
    }

    #[test]
    fn content_margin_keeps_left_padding_without_line_numbers() {
        assert_eq!(editor_content_margin(32, false), egui::Margin::same(32));
    }

    #[test]
    fn zero_gutter_keeps_cursor_inside_viewport_clip() {
        assert_eq!(
            editor_content_margin(0, false),
            egui::Margin {
                left: 1,
                right: 0,
                top: 0,
                bottom: 0,
            }
        );
    }

    #[test]
    fn body_viewport_is_the_text_lane_after_the_gutter() {
        let rect = |x: f32, y: f32, w: f32, h: f32| {
            egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
        };
        // (viewport, content left, body rect, expected width, expected height)
        for (viewport, content_left, body_rect, width, height) in [
            // The gutter narrows the lane.
            (
                rect(0.0, 40.0, 900.0, 300.0),
                10.0,
                rect(70.0, 40.0, 1200.0, 300.0),
                840.0,
                300.0,
            ),
            // The viewport wins over a stale available width.
            (
                rect(0.0, 0.0, 600.0, 240.0),
                100.0,
                rect(124.0, 0.0, 1200.0, 240.0),
                576.0,
                240.0,
            ),
            // Scrolled sideways, the gutter is out of view (it starts left of
            // the pane at x = 10) but the lane keeps its width.
            (
                rect(400.0, 40.0, 900.0, 300.0),
                -390.0,
                rect(-330.0, 40.0, 1200.0, 300.0),
                840.0,
                300.0,
            ),
            // A negative transient viewport still yields a usable lane.
            (
                egui::Rect::from_min_max(egui::pos2(10.0, 10.0), egui::pos2(8.0, 8.0)),
                0.0,
                rect(24.0, 0.0, 100.0, 100.0),
                1.0,
                0.0,
            ),
        ] {
            let narrowed = body_viewport(Some(viewport), content_left, body_rect).unwrap();
            assert_eq!(narrowed.min, viewport.min);
            assert_eq!((narrowed.width(), narrowed.height()), (width, height));
        }
    }
}
