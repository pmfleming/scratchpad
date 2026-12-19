//! The name of a tab whose active file has Markdown view on takes the
//! Headings colour, made readable on the tab's own backgrounds.
use crate::app::color_contrast::ensure_contrast;
use crate::app::services::settings_store::AppSettings;
use crate::app::theme::{header_bg, tab_active_bg, tab_hover_bg, text_primary};
use eframe::egui::{self, Color32};

/// Said by the tooltip and the accessible description, so the colour is
/// not the only sign.
pub(crate) const MARKDOWN_VIEW_ON: &str = "Markdown view on";

/// Contrast a tab name needs on every background it is drawn on.
const MIN_CONTRAST: f32 = 4.5;

/// (dark mode, Headings colour, editor background): what the colour depends on.
type Key = (bool, Color32, Color32);

/// The Headings colour stepped toward the primary text colour until it reads
/// at 4.5:1 on an active, hovered and idle tab and on the overflow list
/// (the editor background). Kept per theme and palette in egui's memory.
pub(crate) fn markdown_label_color(ui: &egui::Ui, settings: &AppSettings) -> Color32 {
    let heading = settings.editor_heading_color();
    let editor = settings.editor_background_color();
    let key: Key = (ui.visuals().dark_mode, heading, editor);
    let id = egui::Id::unique("tab_strip.markdown_label_color");
    if let Some((cached, color)) = ui.data(|data| data.get_temp::<(Key, Color32)>(id))
        && cached == key
    {
        return color;
    }
    let backgrounds = [tab_active_bg(ui), tab_hover_bg(ui), header_bg(ui), editor];
    let color = ensure_contrast(heading, text_primary(ui), &backgrounds, MIN_CONTRAST);
    ui.data_mut(|data| data.insert_temp(id, (key, color)));
    color
}

impl super::tab_cell::TabPresentation {
    /// The name's colour, when the tab's active file has Markdown view on.
    pub(crate) fn label_color(&self, ui: &egui::Ui, settings: &AppSettings) -> Option<Color32> {
        self.markdown.then(|| markdown_label_color(ui, settings))
    }
}

#[cfg(test)]
pub(crate) mod tests;
