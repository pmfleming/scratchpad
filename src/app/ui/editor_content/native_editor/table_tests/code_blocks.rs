//! Fenced code in Markdown view: the bundled monospace face, one editor row
//! per row at every scale, a band behind every row of the block, and the
//! caret, pointer and selection following the code's own glyphs.
use super::emphasis::highlighted;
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

/// The lines of `galley` whose every char is laid out in the code font,
/// read from the job section that holds each char (a line break has no
/// glyph, so how the sections cut at line breaks does not matter).
fn in_code_font(galley: &egui::Galley) -> Vec<&str> {
    let job = &galley.job;
    let family = code_font_family();
    let code = |byte: usize| {
        job.sections.iter().any(|s| {
            (s.byte_range.start.0..s.byte_range.end.0).contains(&byte)
                && s.format.font_id.family == family
        })
    };
    let mut start = 0;
    job.text
        .split('\n')
        .filter(|line| {
            let bytes = start..start + line.len();
            start = bytes.end + 1;
            !line.is_empty() && bytes.into_iter().all(code)
        })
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
        let tops: Vec<f32> = galley.rows.iter().map(|row| row.rect().min.y).collect();
        assert!(
            tops.iter()
                .enumerate()
                .all(|(row, top)| (top - row as f32 * heights[0]).abs() < 0.01 * (row + 1) as f32),
            "scale {scale}: each row starts where the one above ends (to within the rounding to pixels): {tops:?}"
        );
    }
}

/// `job` with each section cut after every line break in it, as the code
/// font's sections were cut when each fenced line was a section of its own.
fn cut_at_line_breaks(job: &egui::text::LayoutJob) -> egui::text::LayoutJob {
    let mut cut = job.clone();
    cut.sections = job
        .sections
        .iter()
        .flat_map(|section| {
            let (start, end) = (section.byte_range.start.0, section.byte_range.end.0);
            let breaks = job.text[start..end].match_indices('\n');
            let mut ends: Vec<usize> = breaks.map(|(at, _)| start + at + 1).collect();
            ends.retain(|&at| at < end);
            ends.push(end);
            let starts = std::iter::once(start).chain(ends.clone());
            starts
                .zip(ends)
                .map(|(from, to)| egui::text::LayoutSection {
                    byte_range: egui::text::ByteIndex(from)..egui::text::ByteIndex(to),
                    ..section.clone()
                })
        })
        .collect();
    cut
}

#[test]
fn a_block_in_one_section_lays_out_as_with_a_section_per_line() {
    let _metrics = metrics_guard();
    for scale in SCALES {
        let mut ed = editor(CODE, scale);
        let galley = ed.settle().galley;
        let cut = cut_at_line_breaks(&galley.job);
        assert!(
            cut.sections.len() > galley.job.sections.len(),
            "scale {scale}: a block spans lines in one section"
        );
        let per_line = ed.ctx.fonts_mut(|fonts| fonts.layout_job(cut));
        let rows = |galley: &egui::Galley| -> Vec<(egui::Rect, Vec<(char, egui::Pos2)>)> {
            let glyphs = |row: &egui::epaint::text::PlacedRow| {
                row.glyphs
                    .iter()
                    .map(|g| (g.chr, row.pos + g.pos.to_vec2()))
                    .collect()
            };
            galley
                .rows
                .iter()
                .map(|row| (row.rect(), glyphs(row)))
                .collect()
        };
        assert_eq!(rows(&galley), rows(&per_line), "scale {scale}");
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
            if let egui::Shape::Mesh(mesh) = shape {
                let quads = mesh.vertices.chunks(4).filter(|quad| quad[0].color == fill);
                bands.extend(quads.map(|quad| {
                    egui::Rect::from_points(&quad.iter().map(|v| v.pos).collect::<Vec<_>>())
                }));
            }
        });
        assert_eq!(bands.len(), 1, "scale {scale}: one merged band");
        let band = bands[0];
        assert!(band.width() >= 700.0, "scale {scale}: full width");
        let on_pixels = [band.min, band.max]
            .iter()
            .all(|corner| ((*corner * scale) - (*corner * scale).round()).length() < 1e-3);
        assert!(
            on_pixels,
            "scale {scale}: edges on pixel boundaries: {band:?}"
        );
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
    let in_code = highlighted(&galley.job, |format| {
        format.font_id.family == code_font_family()
    });
    assert_eq!(in_code, [("main", true), ("x =", true)]);
}
