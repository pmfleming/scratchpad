//! The magnifying glass at the start of a field whose text is something to
//! look for: the Settings search, the search panel's Find, the tab list's
//! Filter and the history file search.
use eframe::egui::{self, AtomExt as _};

/// `edit` with a magnifying glass before its hint and its text: the icon
/// font at the size of the field's own text, in the muted text colour, then
/// a space; on a field of several lines (`multiline`), beside the first.
/// It is drawn only: the field keeps its accessible name.
pub(crate) fn with_search_icon<'t>(
    ui: &egui::Ui,
    edit: egui::TextEdit<'t>,
    multiline: bool,
) -> egui::TextEdit<'t> {
    let font = egui::FontSelection::Default.resolve(ui.style());
    let icon = egui::RichText::new(egui_phosphor::MAGNIFYING_GLASS)
        .font(egui_phosphor::font_id(font.size))
        .color(crate::app::theme::weak_text(ui));
    if multiline {
        // A field of several lines centres what precedes its text: the icon
        // goes to the top, in a line as high as the text's.
        let top = egui::Align2::LEFT_TOP;
        let icon = icon.line_height(Some(ui.fonts_mut(|fonts| fonts.row_height(&font))));
        edit.prefix(" ".atom_align(top))
            .prefix(icon.atom_align(top))
    } else {
        edit.prefix(" ").prefix(icon)
    }
}
