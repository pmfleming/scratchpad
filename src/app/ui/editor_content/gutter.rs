use super::editor_row_height;
use crate::app::capacity_metrics::{FramePhase, record_frame_phase};
use crate::app::domain::{BufferState, FontsEpoch, LineNumberGalleys};
use crate::app::ui::scrolling::{DisplayRow, DisplaySnapshot};
use crate::app::ui::widget_ids::{self, WidgetRole};
use eframe::egui;
use std::time::Instant;

/// What `Ui::separator` takes.
const SEPARATOR_WIDTH: f32 = 6.0;

/// How the gutter is drawn.
#[derive(Clone, Copy)]
pub(crate) struct GutterStyle<'a> {
    pub(crate) font_id: &'a egui::FontId,
    pub(crate) text_color: egui::Color32,
    pub(crate) background_color: egui::Color32,
}

/// The line numbers of a frame: their font and colour, and the galleys
/// kept from the last frame.
struct Numbers<'a> {
    galleys: &'a mut LineNumberGalleys,
    font_id: &'a egui::FontId,
    color: egui::Color32,
}

impl GutterStyle<'_> {
    fn number_color(self) -> egui::Color32 {
        self.text_color.gamma_multiply(0.62)
    }
}

/// Takes the room for the line numbers left of the text, going by the rows
/// shown last. Returns it for [`paint_line_numbers`], once the text is laid
/// out: numbers painted before it would be where the rows were a frame ago.
pub(crate) fn render_line_number_gutter(
    ui: &mut egui::Ui,
    buffer: &BufferState,
    previous_snapshot: Option<&DisplaySnapshot>,
    style: GutterStyle<'_>,
) -> egui::Rect {
    let started_at = Instant::now();
    let line_count = buffer.line_count();
    let font_id = style.font_id;
    let color = style.number_color();
    let gutter_width = gutter_width(ui, font_id, color, previous_snapshot, line_count);
    let gutter = ui.allocate_ui_with_layout(
        egui::vec2(gutter_width, ui.available_height()),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, style.background_color);
            ui.set_width(gutter_width);
            let row_height = editor_row_height(ui, font_id);
            let snapshot = matching_row_height_snapshot(previous_snapshot, row_height);
            let height = snapshot.map_or(row_height * line_count.max(1) as f32, |snapshot| {
                snapshot.content_height().max(ui.available_height())
            });
            let response = widget_ids::allocate_exact_rect_interact(
                ui,
                egui::vec2(ui.available_width(), height),
                ("editor_gutter", WidgetRole::TextEdit),
                egui::Sense::hover(),
                "editor_gutter",
            );
            response.rect
        },
    );
    record_frame_phase(FramePhase::Gutter, started_at.elapsed());
    gutter.inner
}

/// Paints the number of each line beside its first row of `snapshot`, in the
/// `gutter` [`render_line_number_gutter`] made room for.
pub(crate) fn paint_line_numbers(
    ui: &egui::Ui,
    gutter: egui::Rect,
    line_count: usize,
    line_numbers: &mut LineNumberGalleys,
    viewport: Option<egui::Rect>,
    snapshot: Option<&DisplaySnapshot>,
    style: GutterStyle<'_>,
) {
    let started_at = Instant::now();
    let color = style.number_color();
    line_numbers.begin(FontsEpoch::current(ui.ctx()), style.font_id, color);
    let mut numbers = Numbers {
        galleys: line_numbers,
        font_id: style.font_id,
        color,
    };
    let row_height = editor_row_height(ui, style.font_id);
    if let Some(snapshot) = matching_row_height_snapshot(snapshot, row_height) {
        paint_gutter_rows(ui, gutter, &mut numbers, snapshot_gutter_rows(snapshot));
    } else {
        let rows = fallback_gutter_rows(line_count, row_height, viewport);
        paint_gutter_rows(ui, gutter, &mut numbers, rows);
    }
    record_frame_phase(FramePhase::Gutter, started_at.elapsed());
}

/// The room the line numbers and the line beside them take.
pub(crate) fn width(
    ui: &mut egui::Ui,
    buffer: &BufferState,
    previous_snapshot: Option<&DisplaySnapshot>,
    style: GutterStyle<'_>,
) -> f32 {
    let lines = buffer.line_count();
    let color = style.number_color();
    gutter_width(ui, style.font_id, color, previous_snapshot, lines) + SEPARATOR_WIDTH
}

fn gutter_width(
    ui: &mut egui::Ui,
    font_id: &egui::FontId,
    color: egui::Color32,
    previous_snapshot: Option<&DisplaySnapshot>,
    line_count: usize,
) -> f32 {
    let max_number = max_gutter_line_number(previous_snapshot, line_count);
    let digits = gutter_digit_count(max_number);
    ui.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap("0".repeat(digits), font_id.clone(), color)
            .size()
            .x
    }) + 16.0
}

fn gutter_digit_count(max_number: usize) -> usize {
    max_number.max(1).to_string().len()
}

fn matching_row_height_snapshot(
    snapshot: Option<&DisplaySnapshot>,
    row_height: f32,
) -> Option<&DisplaySnapshot> {
    snapshot.filter(|snap| (snap.row_height() - row_height).abs() < 0.01)
}

fn paint_gutter_rows(
    ui: &egui::Ui,
    rect: egui::Rect,
    numbers: &mut Numbers<'_>,
    rows: impl Iterator<Item = (f32, usize)>,
) {
    let painter = ui.painter();

    for (row_top, line_number) in rows {
        let galley = numbers.galleys.galley(line_number, || {
            painter.layout_no_wrap(
                line_number.to_string(),
                numbers.font_id.clone(),
                numbers.color,
            )
        });
        // Placed as `Painter::text` places it.
        let anchor = egui::pos2(rect.right() - 8.0, rect.top() + row_top);
        let pos = egui::Align2::RIGHT_TOP
            .anchor_size(anchor, galley.size())
            .min;
        painter.galley(pos, galley, numbers.color);
    }
}

fn snapshot_gutter_rows(snapshot: &DisplaySnapshot) -> impl Iterator<Item = (f32, usize)> + '_ {
    let row_count = snapshot.row_count();
    let mut prev_logical: Option<u32> = None;
    (0..row_count).filter_map(move |i| {
        let row = DisplayRow(i);
        if !snapshot.row_has_height(row) {
            // A grid's hidden delimiter line: no number.
            return None;
        }
        let row_top = snapshot.row_top(row)?;
        let logical = snapshot.logical_line_for(row)?;
        let is_leading = prev_logical != Some(logical);
        prev_logical = Some(logical);
        is_leading.then_some((row_top, logical as usize + 1))
    })
}

fn fallback_gutter_rows(
    line_count: usize,
    row_height: f32,
    viewport: Option<egui::Rect>,
) -> impl Iterator<Item = (f32, usize)> {
    let row_count = line_count.max(1);
    let range = fallback_gutter_row_range(row_count, row_height, viewport);
    range.map(move |row_index| (row_height * row_index as f32, row_index + 1))
}

fn fallback_gutter_row_range(
    row_count: usize,
    row_height: f32,
    viewport: Option<egui::Rect>,
) -> std::ops::Range<usize> {
    if row_height <= 0.0 {
        return 0..row_count.min(1);
    }

    let Some(viewport) = viewport else {
        return 0..row_count;
    };

    let overscan_rows = 2usize;
    let first = (viewport.min.y / row_height).floor().max(0.0) as usize;
    let last = (viewport.max.y / row_height).ceil().max(1.0) as usize;
    first.saturating_sub(overscan_rows)..(last + overscan_rows).min(row_count)
}

fn max_gutter_line_number(
    previous_snapshot: Option<&DisplaySnapshot>,
    fallback_line_count: usize,
) -> usize {
    previous_snapshot
        .and_then(|snap| {
            let count = snap.row_count();
            if count == 0 {
                return None;
            }
            snap.logical_line_for(DisplayRow(count - 1))
                .map(|n| n as usize + 1)
        })
        .unwrap_or(fallback_line_count)
        .max(fallback_line_count)
}

#[cfg(test)]
mod tests {
    use super::{
        GutterStyle, fallback_gutter_row_range, gutter_digit_count, max_gutter_line_number,
        paint_line_numbers, render_line_number_gutter, snapshot_gutter_rows,
    };
    use crate::app::app_state::test_support::monospace_as_proportional_fonts;
    use crate::app::domain::{BufferState, LineNumberGalleys};
    use crate::app::ui::editor_content::editor_row_height;
    use crate::app::ui::scrolling::DisplaySnapshot;
    use eframe::egui;
    use std::sync::Arc;

    #[test]
    fn wrapped_lines_are_numbered_once_on_their_first_display_row() {
        let ctx = egui::Context::default();
        let font = egui::FontId::monospace(14.0);
        let text = "one\ntwo two two\nthree";
        let buffer = BufferState::new("gutter".into(), text.into(), None);
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let row_height = editor_row_height(ui, &font);
            let galley = ui.fonts_mut(|fonts| {
                fonts.layout(text.into(), font.clone(), egui::Color32::WHITE, 40.0)
            });
            let snapshot = DisplaySnapshot::from_galley(&galley, row_height, 0, (0, 0), 0.0, &[]);
            assert!(snapshot.row_count() > 3, "the middle line should wrap");
            let numbers = snapshot_gutter_rows(&snapshot)
                .map(|(_, number)| number)
                .collect::<Vec<_>>();
            assert_eq!(numbers, [1, 2, 3]);
            assert_eq!(max_gutter_line_number(Some(&snapshot), 2), 3);
            assert_eq!(max_gutter_line_number(None, 2), 2);

            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 40.0));
            for (viewport, snapshot) in [(None, Some(&snapshot)), (Some(viewport), None)] {
                let style = style(&font, egui::Color32::WHITE);
                let gutter = render_line_number_gutter(ui, &buffer, snapshot, style);
                let mut galleys = LineNumberGalleys::default();
                let count = buffer.line_count();
                paint_line_numbers(ui, gutter, count, &mut galleys, viewport, snapshot, style);
            }
        })
        .drop_without_applying_deltas();
    }

    /// A grid's hidden delimiter line, a row of no height, has no number;
    /// every other line keeps its own, one row apart, at the end of the text
    /// too.
    #[test]
    fn a_row_of_no_height_has_no_number() {
        let ctx = egui::Context::default();
        let font = egui::FontId::monospace(14.0);
        let lines = [
            "prose\n", "| a |\n", "| - |\n", "| b |\n", "\n", "| c |\n", "| - |",
        ];
        ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut job = egui::text::LayoutJob::default();
            for text in lines {
                let mut format = egui::TextFormat::simple(font.clone(), egui::Color32::WHITE);
                if text.contains('-') {
                    format.line_height = Some(0.0);
                }
                job.append(text, 0.0, format);
            }
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            let row_height = editor_row_height(ui, &font);
            let snapshot = DisplaySnapshot::from_galley(&galley, row_height, 0, (4, 4), 0.0, &[]);
            let (tops, numbers): (Vec<f32>, Vec<usize>) = snapshot_gutter_rows(&snapshot).unzip();
            assert_eq!(numbers, [5, 6, 8, 9, 10]);
            for pair in tops.windows(2) {
                assert_eq!(
                    pair[1] - pair[0],
                    galley.rows[0].rect().height(),
                    "{tops:?}"
                );
            }
        })
        .drop_without_applying_deltas();
    }

    #[test]
    fn fallback_gutter_rows_cover_the_viewport_or_the_whole_buffer() {
        let viewport = egui::Rect::from_min_max(egui::pos2(0.0, 200.0), egui::pos2(400.0, 260.0));
        assert_eq!(
            fallback_gutter_row_range(10_000, 20.0, Some(viewport)),
            8..15
        );
        assert_eq!(fallback_gutter_row_range(12, 20.0, None), 0..12);
        assert_eq!(fallback_gutter_row_range(12, 0.0, Some(viewport)), 0..1);
    }

    fn style(font_id: &egui::FontId, text_color: egui::Color32) -> GutterStyle<'_> {
        GutterStyle {
            font_id,
            text_color,
            background_color: egui::Color32::BLACK,
        }
    }

    type Change = fn(&egui::Context, &mut egui::Color32);

    /// Each change between two frames, and whether the numbers painted
    /// before it are painted again after it.
    const CHANGES: [(&str, Change, bool); 4] = [
        ("nothing", |_, _| {}, true),
        (
            "a display scale",
            |ctx, _| ctx.set_pixels_per_point(2.0),
            false,
        ),
        (
            "new fonts",
            |ctx, _| ctx.set_fonts(monospace_as_proportional_fonts()),
            false,
        ),
        (
            "a text colour",
            |_, color| *color = egui::Color32::LIGHT_BLUE,
            false,
        ),
    ];

    #[test]
    fn line_numbers_are_painted_again_until_their_fonts_or_style_change() {
        let font = egui::FontId::monospace(14.0);
        let buffer = BufferState::new("gutter".into(), "line\n".repeat(30), None);
        for (change, apply, reused) in CHANGES {
            let ctx = egui::Context::default();
            let mut galleys = LineNumberGalleys::default();
            let mut color = egui::Color32::WHITE;
            let before = gutter_numbers(&ctx, &buffer, &mut galleys, &font, color);
            apply(&ctx, &mut color);
            let after = gutter_numbers(&ctx, &buffer, &mut galleys, &font, color);
            let texts: Vec<_> = after.iter().map(|(galley, _)| galley.text()).collect();
            let expected: Vec<_> = (1..=31).map(|number| number.to_string()).collect();
            assert_eq!(texts, expected, "{change}: numbers");
            let right = after[0].1.x + after[0].0.size().x;
            for ((before, _), (after, pos)) in before.iter().zip(&after) {
                assert_eq!(Arc::ptr_eq(before, after), reused, "{change}: kept");
                let fresh = ctx.fonts_mut(|fonts| {
                    let color = color.gamma_multiply(0.62);
                    fonts.layout_no_wrap(after.text().to_owned(), font.clone(), color)
                });
                assert!(**after == *fresh, "{change}: painted stale");
                assert_eq!(pos.x + after.size().x, right, "{change}: right-aligned");
            }
        }
    }

    /// The line numbers one gutter frame paints, with their positions.
    fn gutter_numbers(
        ctx: &egui::Context,
        buffer: &BufferState,
        galleys: &mut LineNumberGalleys,
        font: &egui::FontId,
        color: egui::Color32,
    ) -> Vec<(Arc<egui::Galley>, egui::Pos2)> {
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let style = style(font, color);
            let gutter = render_line_number_gutter(ui, buffer, None, style);
            paint_line_numbers(ui, gutter, buffer.line_count(), galleys, None, None, style);
        });
        let numbers = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some((Arc::clone(&text.galley), text.pos)),
                _ => None,
            })
            .collect();
        output.drop_without_applying_deltas();
        numbers
    }

    #[test]
    fn gutter_digits_follow_line_count_without_fixed_three_digit_floor() {
        assert_eq!(gutter_digit_count(0), 1);
        assert_eq!(gutter_digit_count(9), 1);
        assert_eq!(gutter_digit_count(10), 2);
        assert_eq!(gutter_digit_count(999), 3);
    }
}
