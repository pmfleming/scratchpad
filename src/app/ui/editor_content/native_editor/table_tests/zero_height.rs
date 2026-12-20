//! What a grid's hidden delimiter line relies on in egui: a line whose
//! sections all have a line height of zero is a row of no height, the next
//! row sits directly under the one before it, and the line's text stays in
//! the galley, through egui's `layout_job` and through the view's paragraph
//! galleys alike, at every display scale.
use super::support::SCALES;
use crate::app::domain::ParagraphGalleys;
use eframe::egui::{self, text::LayoutJob};
use std::sync::Arc;

const LINES: [&str; 3] = ["| Name | Qty |\n", "| --- | ---: |\n", "| Apples | 3 |"];

fn job(hidden: bool) -> LayoutJob {
    let mut job = LayoutJob::default();
    for (line, text) in LINES.into_iter().enumerate() {
        let mut format =
            egui::TextFormat::simple(egui::FontId::monospace(14.0), egui::Color32::WHITE);
        if hidden && line == 1 {
            format.line_height = Some(0.0);
            format.color = egui::Color32::TRANSPARENT;
        }
        job.append(text, 0.0, format);
    }
    job
}

fn laid_out(scale: f32, paragraphs: bool) -> [Arc<egui::Galley>; 2] {
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(scale);
    let mut store = ParagraphGalleys::default();
    let mut galleys = None;
    let output = ctx.run_ui(egui::RawInput::default(), |ui| {
        let mut layout = |job| {
            if paragraphs {
                store.layout(ui.ctx(), Arc::new(job))
            } else {
                ui.fonts_mut(|fonts| fonts.layout_job(job))
            }
        };
        galleys = Some([layout(job(true)), layout(job(false))]);
    });
    output.drop_without_applying_deltas();
    galleys.expect("a pass ran")
}

#[test]
fn a_line_of_zero_line_height_is_a_row_of_no_height() {
    for scale in SCALES {
        for (route, paragraphs) in [("layout_job", false), ("paragraph galleys", true)] {
            let label = format!("{route} at scale {scale}");
            let [hidden, plain] = laid_out(scale, paragraphs);
            assert_eq!(hidden.text(), plain.text(), "{label}: text");
            assert_eq!(hidden.end().index, plain.end().index, "{label}: chars");
            assert_eq!(hidden.rows.len(), 3, "{label}: rows");
            for (row, (hidden_row, plain_row)) in hidden.rows.iter().zip(&plain.rows).enumerate() {
                assert_eq!(
                    hidden_row.char_count_including_newline(),
                    plain_row.char_count_including_newline(),
                    "{label}: chars of row {row}"
                );
            }
            let [header, rule, body] = [0, 1, 2].map(|row| hidden.rows[row].rect());
            assert_eq!(rule.height(), 0.0, "{label}: the hidden row's height");
            assert_eq!(rule.min.y, header.max.y, "{label}: the hidden row's top");
            assert_eq!(body.min.y, header.max.y, "{label}: the row after it");
            assert_eq!(
                body.height(),
                plain.rows[2].rect().height(),
                "{label}: the row after it keeps its height"
            );
            assert_eq!(
                hidden.rect.height(),
                plain.rect.height() - plain.rows[1].rect().height(),
                "{label}: the galley's height"
            );
        }
    }
}
