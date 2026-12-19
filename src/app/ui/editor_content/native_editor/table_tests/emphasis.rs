//! Emphasis and code spans in Markdown view: styled without moving a
//! character (the slant, colours and chips change no advance), in prose and
//! in grid cells, with selection and search colours winning but the slant
//! kept.
use super::support::{Ed, SCALES, char_index, metrics_guard};
use eframe::egui;

const PROSE: &str = "Prose with *italic*, _also_, **strong** and ***both***.\n\
Nested **a *b* c** and `code *x*` and ``a `t` b``, AV*To*Wa.\n\
Not: snake_case, 2 * 3 * 4, \\*esc\\*, ** a **.\n\
# Heading *em* and `code`\n\
é *ü* 東京 **ß**";

/// Every row's top, and every glyph's x, of `galley`.
fn geometry(galley: &egui::Galley) -> Vec<(f32, Vec<f32>)> {
    galley
        .rows
        .iter()
        .map(|row| {
            let xs = row.glyphs.iter().map(|glyph| row.pos.x + glyph.pos.x);
            (row.pos.y, xs.collect())
        })
        .collect()
}

fn settled(text: &str, markdown: bool, scale: f32) -> std::sync::Arc<egui::Galley> {
    let mut ed = Ed::new(text, markdown).with_proportional_font(16.0);
    ed.ctx.set_pixels_per_point(scale);
    ed.settle().galley
}

#[test]
fn markdown_on_moves_no_glyph_of_emphasis_or_code_spans() {
    let _metrics = metrics_guard();
    for scale in SCALES {
        let on = settled(PROSE, true, scale);
        let off = settled(PROSE, false, scale);
        let formats: Vec<_> = on.job.sections.iter().map(|s| &s.format).collect();
        assert!(formats.iter().any(|f| f.italics), "scale {scale}: no slant");
        assert!(
            formats
                .iter()
                .any(|f| f.background != egui::Color32::TRANSPARENT),
            "scale {scale}: no chip"
        );
        assert_eq!(geometry(&on), geometry(&off), "scale {scale}");
    }
}

/// The x of every glyph of `galley` by char index (`NaN` for a line break).
fn glyph_xs(galley: &egui::Galley) -> Vec<f32> {
    let mut xs = Vec::new();
    for row in &galley.rows {
        xs.extend(row.glyphs.iter().map(|glyph| row.pos.x + glyph.pos.x));
        if row.ends_with_newline {
            xs.push(f32::NAN);
        }
    }
    xs
}

#[test]
fn emphasis_in_a_cell_moves_nothing_inside_the_cell() {
    let _metrics = metrics_guard();
    let text = "| *Col* | **b** |\n| --- | --- |\n| `x` | _y_ AV*To* |\n";
    for scale in SCALES {
        let mut ed = Ed::new(text, true).with_proportional_font(16.0);
        ed.ctx.set_pixels_per_point(scale);
        let grid = ed.settle().galley;
        let parts = ed.parts().expect("a grid");
        let slanted = parts.part_jobs.iter().flat_map(|job| &job.sections);
        assert!(slanted.clone().any(|s| s.format.italics), "scale {scale}");
        let plain = settled(text, false, scale);
        let (on, off) = (glyph_xs(&grid), glyph_xs(&plain));
        for cell in &parts.tables[0].cells {
            let shifts = |xs: &[f32]| -> Vec<f32> {
                xs[cell.clone()]
                    .iter()
                    .map(|x| x - xs[cell.start])
                    .collect()
            };
            // The grid places a cell at a fraction of a pixel, plain text at a
            // whole one: glyphs snap to pixels from there.
            let close = shifts(&on)
                .iter()
                .zip(shifts(&off))
                .all(|(on, off)| (on - off).abs() <= 1.0 / scale + 1e-3);
            assert!(close, "scale {scale}, cell {cell:?}");
        }
    }
}

#[test]
fn the_selection_colour_wins_and_the_slant_stays() {
    let _metrics = metrics_guard();
    let text = "a *slanted* and **strong** word";
    let mut ed = Ed::new(text, true);
    let start = char_index(text, "slanted");
    ed.select(start, char_index(text, "strong") + 3);
    let frame = ed.settle();
    let job = &frame.galley.job;
    let selected: Vec<_> = job
        .sections
        .iter()
        .filter(|s| s.format.background != egui::Color32::TRANSPARENT)
        .map(|s| {
            (
                &job.text[s.byte_range.start.0..s.byte_range.end.0],
                s.format.italics,
            )
        })
        .collect();
    assert_eq!(selected, [("slanted", true), ("* and **str", false)]);
    let colours: std::collections::HashSet<_> = job
        .sections
        .iter()
        .filter(|s| s.format.background != egui::Color32::TRANSPARENT)
        .map(|s| s.format.color)
        .collect();
    assert_eq!(colours.len(), 1, "one selection text colour: {colours:?}");
}

#[test]
fn a_search_hit_recolours_emphasis_and_keeps_its_slant() {
    let _metrics = metrics_guard();
    let text = "a *slanted* and **strong** word";
    for (case, active) in [("passive", None), ("active", Some(0))] {
        let mut ed = Ed::new(text, true);
        let start = char_index(text, "slanted");
        ed.view.search_highlights = crate::app::domain::SearchHighlightState {
            ranges: std::iter::once(start..start + 7).collect(),
            active_range_index: active,
        };
        let job = ed.settle().galley.job.clone();
        let hits: Vec<_> = job
            .sections
            .iter()
            .filter(|s| s.format.background != egui::Color32::TRANSPARENT)
            .map(|s| {
                (
                    &job.text[s.byte_range.start.0..s.byte_range.end.0],
                    s.format.italics,
                )
            })
            .collect();
        assert_eq!(hits, [("slanted", true)], "{case}");
    }
}
