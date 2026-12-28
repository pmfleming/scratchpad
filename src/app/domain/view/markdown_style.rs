//! The colours Markdown view draws with, derived from the editor palette.
use crate::app::color_contrast::{ensure_contrast, hue_turned};
use eframe::egui::Color32;
use std::cell::Cell;

/// Contrast of text that must be read (WCAG AA).
const TEXT_CONTRAST: f32 = 4.5;
/// Contrast of dimmed markers: still legible, clearly quieter than text.
const MARKER_CONTRAST: f32 = 3.0;
/// How far the code band moves from the background toward the text.
const BAND_WEIGHT: f32 = 0.07;
/// How far code text moves from the text toward the background.
const CODE_SOFTENING: f32 = 0.15;

/// How far the hue of a link is from that of a heading.
const LINK_TURN: f32 = -0.17;

/// How Markdown is drawn in a view. Part of the layout cache key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct MarkdownStyle {
    pub(crate) heading_color: Color32,
    /// Strong emphasis: the heading colour's opposite hue, so it reads as
    /// emphasis and not as a heading.
    pub(crate) strong_color: Color32,
    /// Code spans and fenced code.
    pub(crate) code_color: Color32,
    /// The text of a link, underlined too.
    pub(crate) link_color: Color32,
    /// Emphasis and code delimiters, addresses, and fence lines.
    pub(crate) marker_color: Color32,
    /// The band under fenced code and the chip under a code span.
    pub(crate) code_background: Color32,
}

impl MarkdownStyle {
    /// The style for text drawn in `text` on `background`, headings in
    /// `heading`. Text colours keep 4.5:1 on the background (markers 3:1)
    /// wherever the palette allows it.
    #[must_use]
    pub(crate) fn from_palette(text: Color32, background: Color32, heading: Color32) -> Self {
        let on_background = [background];
        let code_background = background.lerp_to_gamma(text, BAND_WEIGHT);
        Self {
            heading_color: heading,
            strong_color: ensure_contrast(
                hue_turned(heading, 0.5),
                text,
                &on_background,
                TEXT_CONTRAST,
            ),
            link_color: ensure_contrast(
                hue_turned(heading, LINK_TURN),
                text,
                &on_background,
                TEXT_CONTRAST,
            ),
            code_color: ensure_contrast(
                text.lerp_to_gamma(background, CODE_SOFTENING),
                text,
                &[background, code_background],
                TEXT_CONTRAST,
            ),
            marker_color: ensure_contrast(background, text, &on_background, MARKER_CONTRAST),
            code_background,
        }
    }

    /// [`Self::from_palette`], worked out again only when the palette
    /// changes (it is asked for every frame).
    #[must_use]
    pub(crate) fn cached(text: Color32, background: Color32, heading: Color32) -> Self {
        thread_local! {
            static LAST: Cell<Option<([Color32; 3], MarkdownStyle)>> = const { Cell::new(None) };
        }
        let palette = [text, background, heading];
        LAST.with(|last| match last.get() {
            Some((kept, style)) if kept == palette => style,
            _ => {
                let style = Self::from_palette(text, background, heading);
                last.set(Some((palette, style)));
                style
            }
        })
    }

    /// The lowest contrast any of its text colours has on `background`.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn text_contrast(&self, background: Color32) -> f32 {
        [self.strong_color, self.link_color, self.code_color]
            .into_iter()
            .map(|color| crate::app::color_contrast::contrast_ratio(background, color))
            .fold(f32::INFINITY, f32::min)
    }
}

#[cfg(test)]
#[path = "markdown_style_tests.rs"]
mod tests;
