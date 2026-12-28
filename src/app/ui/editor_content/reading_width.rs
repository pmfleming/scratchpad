//! Reading width: with word wrap on, a tab's text is a column in the middle of
//! its pane, no wider than is easy to read.
use eframe::egui;

/// Characters of ordinary text on a line, on average.
const CHARACTERS: f32 = 65.0;
/// Ordinary text, to measure how wide its characters are on average.
const SAMPLE: &str = "The caravan went quietly through the green valley before noon, and nobody asked where it had been.";

/// The width of the column in `font_id`. It follows the zoom, so a line holds
/// the same text at any size.
pub(super) fn column_width(ui: &egui::Ui, font_id: &egui::FontId) -> f32 {
    let sample = ui.fonts_mut(|fonts| {
        let sample = SAMPLE.to_owned();
        let galley = fonts.layout_no_wrap(sample, font_id.clone(), egui::Color32::PLACEHOLDER);
        galley.size().x
    });
    (sample / SAMPLE.len() as f32 * CHARACTERS).ceil()
}

/// How far from the left edge of a pane `width` wide its text starts.
pub(super) fn text_left(width: f32, column: f32) -> f32 {
    ((width - column) / 2.0).floor().max(0.0)
}
