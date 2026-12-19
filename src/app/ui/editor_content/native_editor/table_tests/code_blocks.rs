//! Fenced code in Markdown view: the bundled monospace face, one editor row
//! per row at every scale, a band behind every row of the block, and the
//! caret, pointer and selection following the code's own glyphs.
use super::support::{
    BACKGROUND, Ed, HEADING, SCALES, caret_rect, char_index, for_each_shape, glyph_left,
    metrics_guard,
};
use crate::app::domain::MarkdownStyle;
use crate::app::fonts::{
    EDITOR_FONT_FAMILY, EditorFontPreset, EditorFontSelection, apply_editor_fonts, code_font_family,
};
use eframe::egui;

const CODE: &str = "prose\n```rust\nfn main() {\n\n\tlet x = \"tab\";\n    let long = \"a line of code long enough to wrap at the width of the view, twice over, so that it takes three rows of the band and more\";\n}\n```\nafter";

/// An editor on `text` with the application's fonts, at `scale`.
fn editor(text: &str, scale: f32) -> Ed {
    let mut ed = Ed::new(text, true);
    let standard = EditorFontSelection::scratchpad(EditorFontPreset::Standard);
    apply_editor_fonts(&ed.ctx, &standard, 4.0).unwrap();
    ed.font = egui::FontId::new(16.0, egui::FontFamily::Name(EDITOR_FONT_FAMILY.into()));
    ed.ctx.set_pixels_per_point(scale);
    ed
}

fn in_code_font(galley: &egui::Galley) -> Vec<&str> {
    let job = &galley.job;
    let family = code_font_family();
    job.sections
        .iter()
        .filter(|s| s.format.font_id.family == family)
        .map(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0])
        .collect()
}

#[test]
fn code_rows_are_one_editor_row_high_at_every_scale() {
    let _metrics = metrics_guard();
    for scale in SCALES {
        let mut ed = editor(CODE, scale);
        let galley = ed.settle().galley;
        let code = in_code_font(&galley);
        assert_eq!(code.first(), Some(&"```rust"), "scale {scale}: {code:?}");
        assert!(code.contains(&"}"), "scale {scale}: {code:?}");
        assert!(!code.contains(&"after"), "scale {scale}");
        let heights: Vec<f32> = galley.rows.iter().map(|row| row.rect().height()).collect();
        assert!(
            galley.rows.len() > CODE.lines().count(),
            "scale {scale}: the long line wraps"
        );
        assert!(
            heights
                .iter()
                .all(|height| (height - heights[0]).abs() < 1e-3),
            "scale {scale}: {heights:?}"
        );
    }
}

#[test]
fn the_band_covers_every_row_of_the_block_and_nothing_else() {
    let _metrics = metrics_guard();
    let fill =
        MarkdownStyle::from_palette(egui::Color32::WHITE, BACKGROUND, HEADING).code_background;
    for scale in SCALES {
        let mut ed = editor(CODE, scale);
        let frame = ed.settle();
        let mut bands = Vec::new();
        for_each_shape(&frame.output, |shape, _| {
            if let egui::Shape::Rect(rect) = shape
                && rect.fill == fill
            {
                bands.push(rect.rect);
            }
        });
        assert_eq!(bands.len(), 1, "scale {scale}: one merged band");
        let band = bands[0];
        assert!(band.width() >= 700.0, "scale {scale}: full width");
        let mut line_start = 0;
        for (line, text) in CODE.split('\n').enumerate() {
            let (_, _, middle) = glyph_left(&frame.galley, line_start);
            let covered = band.y_range().contains(frame.origin.y + middle);
            assert_eq!(
                covered,
                (1..=7).contains(&line),
                "scale {scale}, line {line}"
            );
            line_start += text.chars().count() + 1;
        }
    }
}

#[test]
fn caret_and_pointer_follow_the_code_glyphs() {
    let _metrics = metrics_guard();
    for scale in SCALES {
        let mut ed = editor(CODE, scale);
        for needle in ["main", "(", "{", "x ="] {
            let index = char_index(CODE, needle);
            let frame = ed.settle();
            let (_, left, middle) = glyph_left(&frame.galley, index);
            let at = frame.origin + egui::vec2(left + 1.0, middle);
            ed.click(at);
            assert_eq!(ed.cursor(), index, "scale {scale}: click on {needle:?}");
            let caret = caret_rect(&mut ed, index).center().x;
            let expected = frame.origin.x + left;
            assert!(
                (caret - expected).abs() < 0.75,
                "scale {scale}: caret at {needle:?} {caret} != {expected}",
            );
        }
    }
}

#[test]
fn a_fence_opened_and_undone_above_restyles_the_lines_below_each_time() {
    let _metrics = metrics_guard();
    let text = "one\ntwo\nthree\n";
    let mut ed = editor(text, 1.0);
    let before = ed.settle().galley;
    assert!(in_code_font(&before).is_empty());
    ed.caret_at(0);
    ed.type_text("```\n");
    ed.set_markdown(true); // the background pass reaches the lines below
    let fenced = ed.settle().galley;
    assert_eq!(in_code_font(&fenced), ["```", "one", "two", "three"]);
    ed.press_with(egui::Key::Z, egui::Modifiers::COMMAND);
    ed.set_markdown(true);
    let undone = ed.settle().galley;
    assert_eq!(ed.text(), text);
    assert!(in_code_font(&undone).is_empty());
    let xs = |galley: &egui::Galley| -> Vec<f32> {
        let glyphs = galley.rows.iter().flat_map(|row| &row.glyphs);
        glyphs.map(|glyph| glyph.pos.x).collect()
    };
    assert_eq!(
        xs(&undone),
        xs(&before),
        "no paragraph of the code font kept"
    );
}

#[test]
fn search_and_selection_in_code_keep_the_code_font() {
    let _metrics = metrics_guard();
    let mut ed = editor(CODE, 1.0);
    let start = char_index(CODE, "main");
    ed.view.search_highlights = crate::app::domain::SearchHighlightState {
        ranges: std::iter::once(start..start + 4).collect(),
        active_range_index: Some(0),
    };
    let x = char_index(CODE, "x =");
    ed.select(x, x + 3);
    let galley = ed.settle().galley;
    let job = &galley.job;
    let highlighted: Vec<_> = job
        .sections
        .iter()
        .filter(|s| s.format.background != egui::Color32::TRANSPARENT)
        .map(|s| {
            let text = &job.text[s.byte_range.start.0..s.byte_range.end.0];
            (text, s.format.font_id.family == code_font_family())
        })
        .collect();
    assert_eq!(highlighted, [("main", true), ("x =", true)]);
}
