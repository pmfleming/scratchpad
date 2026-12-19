//! What the Markdown attributes of a segment change in its format: the
//! slant of emphasis and the chip under a code span. Neither moves a
//! character: the slant only skews the glyphs, and the chip is a background
//! without side margins (egui gives side margins room in the row).
use super::sweep::Attrs;
use crate::app::domain::MarkdownStyle;
use eframe::egui;

/// Corner radius of a code span's chip, in points.
const CHIP_RADIUS: u8 = 3;

/// `format` with the attributes `attrs` applied: a chip is drawn only
/// where no highlight paints a background.
pub(super) fn decorated(
    mut format: egui::TextFormat,
    attrs: Attrs,
    markdown: Option<&MarkdownStyle>,
) -> egui::TextFormat {
    format.italics = attrs.italic();
    if let Some(markdown) = markdown.filter(|_| attrs.chip())
        && format.background == egui::Color32::TRANSPARENT
    {
        format.background = markdown.code_background;
        format.background_corner_radius = egui::CornerRadius::same(CHIP_RADIUS);
    }
    format
}
