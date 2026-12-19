//! What the Markdown attributes of a segment change in its format: the
//! slant of emphasis, the chip under a code span, and the code font of
//! fenced code. The slant and the chip move no character: the slant only
//! skews the glyphs, and the chip is a background without side margins
//! (egui gives side margins room in the row). The code font changes the
//! advances of fenced lines only, and keeps their rows one editor row high.
use super::sweep::Attrs;
use crate::app::domain::MarkdownStyle;
use eframe::egui;

/// Corner radius of a code span's chip, in points.
const CHIP_RADIUS: u8 = 3;

/// What fenced code is laid out in: the code family at the editor's size,
/// each row as high as an editor row.
pub(super) struct CodeFont {
    font_id: egui::FontId,
    row_height: f32,
}

impl CodeFont {
    /// The code font beside `editor`: the bundled monospace family, or egui's
    /// monospace family where the editor's fonts were not set up (it is only
    /// missing in tests that set their own fonts).
    pub(super) fn beside(ui: &egui::Ui, editor: &egui::FontId) -> Self {
        let code = crate::app::fonts::code_font_family();
        let registered = ui
            .ctx()
            .fonts(|fonts| fonts.definitions().families.contains_key(&code));
        let family = if registered {
            code
        } else {
            egui::FontFamily::Monospace
        };
        Self {
            font_id: egui::FontId::new(editor.size, family),
            row_height: ui.fonts_mut(|fonts| fonts.row_height(editor)),
        }
    }
}

/// `format` with the attributes `attrs` applied: a chip is drawn only
/// where no highlight paints a background.
pub(super) fn decorated(
    mut format: egui::TextFormat,
    attrs: Attrs,
    markdown: Option<&MarkdownStyle>,
    code: Option<&CodeFont>,
) -> egui::TextFormat {
    format.italics = attrs.italic();
    if let Some(markdown) = markdown.filter(|_| attrs.chip())
        && format.background == egui::Color32::TRANSPARENT
    {
        format.background = markdown.code_background;
        format.background_corner_radius = egui::CornerRadius::same(CHIP_RADIUS);
    }
    if let Some(code) = code.filter(|_| attrs.mono()) {
        format.font_id = code.font_id.clone();
        format.line_height = Some(code.row_height);
    }
    format
}
