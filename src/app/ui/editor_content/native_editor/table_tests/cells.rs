//! Column alignment (kerning splits, combining marks, CJK and emoji
//! fallback), and the caret, in-cell selection and IME preedit drawn
//! against the stored cell geometry, at four scales.
use super::super::{CharCursor, CursorRange};
use super::support::{
    Ed, Frame, SCALES, char_index, glyph_left, glyph_right, metrics_guard, pipe_columns,
    selection_style, text_shapes,
};
use crate::app::domain::{ImePreeditState, SearchHighlightState};
use eframe::egui;

/// Columns with kerning pairs, combining marks, CJK and emoji fallback.
const MIXED_TABLE: &str = "| AVAV | WAVE To | e\u{301}te\u{301} na\u{308}ive |\n|---|:---:|---|\n| AV | Ty AVAW | \u{1F642} emoji |\n| \u{1F642}\u{1F642} | 東京 AV | x |\n| short | AVAVAVAVAV | combining o\u{302}o\u{302} |\n";

fn spread(values: &[f32]) -> f32 {
    let max = values.iter().copied().fold(f32::MIN, f32::max);
    let min = values.iter().copied().fold(f32::MAX, f32::min);
    max - min
}

/// The spread of each column's pipe x across rows.
fn column_spreads(galley: &egui::Galley) -> Vec<f32> {
    let columns = pipe_columns(galley);
    (0..columns[0].len())
        .map(|column| spread(&columns.iter().map(|row| row[column]).collect::<Vec<_>>()))
        .collect()
}

/// The smallest gap between a cell's last glyph and its closing pipe.
fn min_gap(galley: &egui::Galley) -> f32 {
    galley
        .rows
        .iter()
        .filter(|row| row.glyphs.first().is_some_and(|glyph| glyph.chr == '|'))
        .flat_map(|row| {
            row.glyphs
                .windows(2)
                .filter(|pair| pair[1].chr == '|' && pair[0].chr != '|')
                .map(|pair| pair[1].pos.x - (pair[0].pos.x + pair[0].advance_width))
        })
        .fold(f32::MAX, f32::min)
}

#[test]
fn columns_align_with_kerning_splits_combining_marks_and_fallback_emoji() {
    let _metrics = metrics_guard();
    let text = format!("Before\n\n{MIXED_TABLE}\nAfter");
    let long = char_index(&text, "AVAVAVAVAV");
    let avaw = char_index(&text, "AVAW");
    let tokyo = char_index(&text, "京 AV") + 3;
    let selection = CursorRange::two(long + 3, long + 6);
    let search = SearchHighlightState {
        ranges: vec![avaw + 3..avaw + 4, tokyo..tokyo + 1],
        active_range_index: Some(0),
    };
    for scale in SCALES {
        let mut columns = Vec::new();
        let mut split_x = Vec::new();
        for highlighted in [false, true] {
            let mut ed = Ed::new(&text, true).with_proportional_font(18.0);
            ed.ctx.set_pixels_per_point(scale);
            if highlighted {
                ed.set_cursor(selection);
                ed.view.search_highlights = search.clone();
            }
            let frame = ed.settle();
            assert!(ed.parts().is_some(), "ppp={scale}: a grid");
            for (column, spread) in column_spreads(&frame.galley).iter().enumerate() {
                assert!(
                    *spread <= 0.5 / scale + 1e-4,
                    "ppp={scale} {highlighted} column {column}"
                );
            }
            let gap = min_gap(&frame.galley);
            assert!(
                gap > 0.25,
                "ppp={scale} {highlighted}: a glyph meets a pipe ({gap})"
            );
            columns.push(pipe_columns(&frame.galley)[0].clone());
            split_x.push(
                [long + 3, long + 6, avaw + 3].map(|index| glyph_left(&frame.galley, index).1),
            );
        }
        assert_eq!(
            columns[0], columns[1],
            "ppp={scale}: highlights moved a column"
        );
        assert_ne!(
            split_x[0], split_x[1],
            "ppp={scale}: the highlights split a kerning pair"
        );
    }
}

#[test]
fn the_fixture_font_kerns_and_falls_back() {
    let ed = Ed::new("", false).with_proportional_font(18.0);
    ed.ctx
        .run_ui(egui::RawInput::default(), |ui| {
            let width = |text: &str| {
                let mut job = egui::text::LayoutJob::single_section(
                    text.to_owned(),
                    egui::TextFormat {
                        font_id: ed.font.clone(),
                        ..Default::default()
                    },
                );
                job.round_output_to_gui = false;
                ui.fonts_mut(|fonts| fonts.layout_job(job))
                    .intrinsic_size()
                    .x
            };
            assert!(width("A") + width("V") - width("AV") > 0.3, "AV kerns");
            assert!(ui.fonts_mut(|fonts| fonts.has_glyph(&ed.font, '東')));
        })
        .drop_without_applying_deltas();
}

const CELL_TABLE: &str = "| Name | A much wider header | Notes |\n|---|---|---|\n| alpha | 1 | wide content here |\n| b || z |\n";

/// A grid with a wide gap after "1" and an empty cell, in a proportional
/// font at `scale`.
fn cell_editor(scale: f32) -> (Ed, String, Frame) {
    let text = format!("Intro\n\n{CELL_TABLE}\nAfter");
    let mut ed = Ed::new(&text, true).with_proportional_font(18.0);
    ed.ctx.set_pixels_per_point(scale);
    let frame = ed.settle();
    assert!(ed.parts().is_some());
    (ed, text, frame)
}

/// The caret rectangle the editor publishes for IME, in screen x.
fn caret_x(ed: &mut Ed, index: usize) -> f32 {
    ed.set_cursor(CursorRange::one(CharCursor::new(index)));
    ed.view.clear_ime_output();
    let frame = ed.frame(Vec::new());
    frame
        .output
        .platform_output
        .ime
        .unwrap()
        .cursor_rect
        .center()
        .x
}

#[test]
fn the_caret_at_a_cell_end_sits_against_the_last_glyph() {
    let _metrics = metrics_guard();
    for scale in SCALES {
        let (mut ed, text, frame) = cell_editor(scale);
        let one = char_index(&text, "1 | wide");
        let cell_end = one + 2;
        let caret = caret_x(&mut ed, cell_end);
        let last_glyph = frame.origin.x + glyph_right(&frame.galley, cell_end - 1);
        let pipe = frame.origin.x + glyph_left(&frame.galley, cell_end).1;
        assert!(
            (caret - last_glyph).abs() < 0.75,
            "ppp={scale}: {caret} {last_glyph}"
        );
        assert!(pipe - caret > 40.0, "the closing pipe is across a wide gap");
        let start = caret_x(&mut ed, one - 1);
        let after_pipe = frame.origin.x + glyph_right(&frame.galley, one - 2);
        assert!(
            (start - after_pipe).abs() < 0.75,
            "ppp={scale}: a cell start"
        );
        let empty = char_index(&text, "|| z") + 1;
        let caret = caret_x(&mut ed, empty);
        let opening = frame.origin.x + glyph_right(&frame.galley, empty - 1);
        assert!((caret - opening).abs() < 0.75, "ppp={scale}: an empty cell");
    }
}

#[test]
fn an_in_cell_selection_ends_at_the_last_glyph() {
    let _metrics = metrics_guard();
    for scale in SCALES {
        let (mut ed, text, _) = cell_editor(scale);
        let one = char_index(&text, "1 | wide");
        ed.set_cursor(CursorRange::two(one - 1, one + 2));
        let frame = ed.settle();
        let fills = [true, false].map(|dark| selection_style().active_background(dark));
        let rects: Vec<egui::Rect> = frame
            .output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(rect) if fills.contains(&rect.fill) => Some(rect.rect),
                _ => None,
            })
            .collect();
        assert_eq!(rects.len(), 1, "ppp={scale}: {rects:?}");
        let right = frame.origin.x + glyph_right(&frame.galley, one + 1);
        let left = frame.origin.x + glyph_left(&frame.galley, one - 1).1;
        assert!((rects[0].right() - right).abs() < 0.75, "ppp={scale}");
        assert!((rects[0].left() - left).abs() < 0.75, "ppp={scale}");
    }
}

#[test]
fn an_ime_preedit_is_clipped_to_the_cell() {
    let _metrics = metrics_guard();
    for scale in SCALES {
        for (needle, offset) in [("1 | wide", 1), ("|| z", 1)] {
            let (mut ed, text, frame) = cell_editor(scale);
            let index = char_index(&text, needle) + offset;
            ed.set_cursor(CursorRange::one(CharCursor::new(index)));
            ed.view.ime_preedit = Some(ImePreeditState::new(
                "長い変換中のテキストがセルの外まで続きます".to_owned(),
                Some(0..4),
            ));
            let painted = ed.frame(Vec::new());
            let shapes = text_shapes(&painted.output);
            let (clip, preedit) = shapes
                .iter()
                .find(|(_, shape)| shape.galley.text().starts_with("長い"))
                .unwrap();
            let chars: Vec<char> = text.chars().collect();
            let open = (0..index).rev().find(|i| chars[*i] == '|').unwrap();
            let close = (index..chars.len()).find(|i| chars[*i] == '|').unwrap();
            let centre = |i: usize| {
                frame.origin.x
                    + f32::midpoint(
                        glyph_left(&frame.galley, i).1,
                        glyph_right(&frame.galley, i),
                    )
            };
            assert!(
                clip.left() >= centre(open) - 0.75,
                "ppp={scale} {needle}: {clip:?}"
            );
            assert!(
                clip.right() <= centre(close) + 0.75,
                "ppp={scale} {needle}: {clip:?}"
            );
            let caret = caret_x(&mut ed, index);
            assert!(
                (preedit.pos.x - caret).abs() < 1.0,
                "the preedit starts at the caret"
            );
        }
    }
}

/// A selection from a wrapped paragraph row to a cell's end on a later row:
/// the paragraph row is highlighted to its end, not to the cell end's x.
#[test]
fn a_selection_ending_at_a_cell_end_highlights_earlier_rows_to_their_end() {
    let _metrics = metrics_guard();
    let paragraph = "alpha beta gamma delta epsilon zeta eta theta iota kappa ".repeat(3);
    let text = format!("{paragraph}\n\n| one | two |\n|---|---|\n| a | b |\n");
    let mut ed = Ed::new(&text, true);
    let frame = ed.settle();
    assert!(ed.parts().is_some(), "a grid");
    let starts = super::support::row_starts(&frame.galley);
    assert!(
        starts.len() > 3 && starts[1] < paragraph.len(),
        "the paragraph wraps"
    );
    let cell_end = char_index(&text, "one |") + 4;
    ed.set_cursor(CursorRange::two(6, cell_end));
    let frame = ed.settle();
    let fills = [true, false].map(|dark| selection_style().active_background(dark));
    let row = &frame.galley.rows[0];
    let top = frame.origin.y + row.min_y();
    let first_row: Vec<egui::Rect> = frame
        .output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(rect) if fills.contains(&rect.fill) => Some(rect.rect),
            _ => None,
        })
        .filter(|rect| (rect.top() - top).abs() < 0.5)
        .collect();
    assert_eq!(first_row.len(), 1, "{first_row:?}");
    let row_end = frame.origin.x + glyph_right(&frame.galley, starts[1] - 1);
    assert!(
        (first_row[0].right() - row_end).abs() < 0.75,
        "{:?} should reach {row_end}",
        first_row[0]
    );
}
