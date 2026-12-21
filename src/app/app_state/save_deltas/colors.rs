//! How the editor marks changed lines: in the tab markers' colours
//! (unsaved green, reloaded orange, disk-problem red), each moved toward
//! the readable text colour until it has 3:1 contrast on the editor
//! background (WCAG 1.4.11), found once per background; and in words for
//! the line under the caret.
use super::LineChanges;
use crate::app::color_contrast::{ensure_contrast, optimal_text_color};
use eframe::egui::Color32;

/// Each kind of marked line: the tab marker's colour
/// (`tab_strip::tab_cell::attention_marker`) and what the editor's
/// accessible description says when the caret's line is marked so.
const MARKERS: [(LineChanges, Color32, &str); 3] = [
    (
        LineChanges::Unsaved,
        Color32::from_rgb(70, 176, 96),
        "This line has unsaved changes.",
    ),
    (
        LineChanges::Reloaded,
        Color32::from_rgb(230, 132, 46),
        "This line changed when the file was reloaded from disk.",
    ),
    (
        LineChanges::DiskChanged,
        Color32::from_rgb(220, 64, 64),
        "This line differs from the file on disk, which changed.",
    ),
];

/// Least contrast with the background.
const MIN_CONTRAST: f32 = 3.0;

/// The row of `changes` in [`MARKERS`].
fn marker(changes: LineChanges) -> usize {
    MARKERS
        .iter()
        .position(|(kind, ..)| *kind == changes)
        .unwrap_or(0)
}

impl LineChanges {
    /// What the editor's accessible description says when the caret's
    /// line is marked.
    pub(crate) fn caret_line_description(self) -> &'static str {
        MARKERS[marker(self)].2
    }
}

/// The colours for one background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LineChangeColors {
    background: Color32,
    colors: [Color32; 3],
}

impl LineChangeColors {
    pub(crate) fn on(background: Color32) -> Self {
        let toward = optimal_text_color(background);
        Self {
            background,
            colors: MARKERS
                .map(|(_, color, _)| ensure_contrast(color, toward, &[background], MIN_CONTRAST)),
        }
    }

    pub(crate) fn background(self) -> Color32 {
        self.background
    }

    pub(crate) fn of(self, changes: LineChanges) -> Color32 {
        self.colors[marker(changes)]
    }
}

#[cfg(test)]
mod tests {
    use super::{LineChangeColors, MARKERS, MIN_CONTRAST};
    use crate::app::color_contrast::contrast_ratio;
    use eframe::egui::Color32;

    #[test]
    fn every_colour_has_three_to_one_on_dark_light_and_custom_backgrounds() {
        for (case, background) in [
            ("dark", Color32::from_rgb(0x23, 0x27, 0x2d)),
            ("light", Color32::WHITE),
            ("custom mid grey", Color32::from_rgb(128, 128, 128)),
            ("custom green", Color32::from_rgb(70, 176, 96)),
            ("custom pale yellow", Color32::from_rgb(250, 240, 200)),
        ] {
            let colors = LineChangeColors::on(background);
            for (changes, marker, _) in MARKERS {
                let color = colors.of(changes);
                assert!(
                    contrast_ratio(color, background) >= MIN_CONTRAST,
                    "{case}: {changes:?} {color:?} on {background:?}"
                );
                if contrast_ratio(marker, background) >= MIN_CONTRAST {
                    assert_eq!(color, marker, "{case}: {changes:?} kept as it is");
                }
            }
        }
    }
}
