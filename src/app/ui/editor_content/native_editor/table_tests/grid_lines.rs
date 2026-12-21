//! The grid lines painted over a table, at every scale, every row one line
//! of text high, where clicks beside the rule under the header land, the
//! caret and selection on the rows, and a selection or search match over
//! the hidden delimiter row.
use super::support::{
    Ed, Frame, SCALES, caret_rect, cells, char_index, for_each_shape, glyph_left, line_of,
    line_start, metrics_guard, selection_rects,
};
use eframe::egui;

/// Tables in the places that bound their grid: header only, one body row,
/// many rows, on the first line and at the end of the file. Each with the
/// number of its rows.
const TABLES: [(&str, &str, usize); 5] = [
    (
        "header only",
        "Intro\n\n| Name | Value |\n|------|------:|\n\nAfter",
        2,
    ),
    (
        "one body row",
        "Intro\n\n| Name | Value |\n|------|------:|\n| alpha | 1 |\n\nAfter",
        3,
    ),
    (
        "long",
        "Intro\n\n| Name | Value |\n|------|------:|\n| a | 1 |\n| b | 2 |\n| c | 3 |\n| d | 4 |\n| e | 5 |\n| f | 6 |\n\nAfter",
        8,
    ),
    (
        "on line 1",
        "| Name | Value |\n|------|------:|\n| alpha | 1 |\n| beta | 2 |\n\nAfter",
        4,
    ),
    (
        "at the end of the file",
        "Intro\n\n| Name | Value |\n|------|------:|\n| alpha | 1 |\n| beta | 2 |",
        4,
    ),
];

/// The grid's line segments in a frame (the only translucent ones), split
/// into vertical and horizontal ones.
struct GridLines {
    vertical: Vec<[egui::Pos2; 2]>,
    horizontal: Vec<[egui::Pos2; 2]>,
}

impl GridLines {
    fn of(frame: &Frame) -> Self {
        let mut segments = Vec::new();
        for_each_shape(&frame.output, |shape, _| {
            if let egui::Shape::LineSegment { points, stroke } = shape
                && stroke.color.a() < u8::MAX
            {
                segments.push(*points);
            }
        });
        let (vertical, horizontal) = segments.into_iter().partition(|[a, b]| a.x == b.x);
        Self {
            vertical,
            horizontal,
        }
    }

    /// The y of every horizontal line, from the top border down.
    fn rules(&self) -> Vec<f32> {
        let mut ys: Vec<f32> = self.horizontal.iter().map(|[a, _]| a.y).collect();
        ys.sort_by(f32::total_cmp);
        ys
    }
}

/// True when `value` points is the centre of a physical pixel.
fn on_pixel_centre(value: f32, scale: f32) -> bool {
    let pixels = value * scale - 0.5;
    (pixels - pixels.round()).abs() < 1e-3
}

/// A settled grid of `text` at `scale`, and its frame.
fn grid_at(text: &str, scale: f32) -> (Ed, Frame) {
    let mut ed = Ed::new(text, true);
    ed.ctx.set_pixels_per_point(scale);
    let frame = ed.settle();
    assert!(ed.parts().is_some(), "a grid");
    (ed, frame)
}

/// One of [`TABLES`] settled as a grid at one of [`SCALES`].
struct Case {
    label: String,
    text: &'static str,
    rows: usize,
    scale: f32,
    ed: Ed,
    frame: Frame,
}

/// Calls `check` with every table of [`TABLES`] at every scale.
fn each_grid(mut check: impl FnMut(Case)) {
    for (name, text, rows) in TABLES {
        for scale in SCALES {
            let (ed, frame) = grid_at(text, scale);
            check(Case {
                label: format!("{name} at {scale}"),
                text,
                rows,
                scale,
                ed,
                frame,
            });
        }
    }
}

/// The screen y range of the row of `text`'s line `line`.
fn row_band(frame: &Frame, text: &str, line: usize) -> egui::Rangef {
    let start = line_start(text, line);
    let row = frame
        .galley
        .layout_from_cursor(egui::text::CCursor::new(start))
        .row;
    let placed = &frame.galley.rows[row];
    let y = frame.origin.y;
    egui::Rangef::new(placed.min_y() + y, placed.max_y() + y)
}

/// Document line of the header of the table in `text`.
fn header_line(text: &str) -> usize {
    line_of(text, char_index(text, "| Name"))
}

#[test]
fn grid_lines_sit_on_pixel_centres_and_vertical_lines_end_on_the_borders() {
    let _metrics = metrics_guard();
    each_grid(|case| {
        let (label, scale) = (&case.label, case.scale);
        let lines = GridLines::of(&case.frame);
        assert_eq!(lines.vertical.len(), 3, "{label}: a line per pipe");
        // The top border, a rule above each body row and the bottom border:
        // one per table line.
        assert_eq!(lines.horizontal.len(), case.rows, "{label}");
        for [a, b] in lines.vertical.iter().chain(&lines.horizontal) {
            for value in [a.x, a.y, b.x, b.y] {
                assert!(on_pixel_centre(value, scale), "{label}: {a:?} {b:?}");
            }
        }
        let rules = lines.rules();
        let (top, bottom) = (rules[0], rules[rules.len() - 1]);
        let (left, right) = lines
            .vertical
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, r), [a, _]| {
                (l.min(a.x), r.max(a.x))
            });
        for [a, b] in &lines.vertical {
            assert_eq!((a.y, b.y), (top, bottom), "{label}: vertical ends");
        }
        for [a, b] in &lines.horizontal {
            assert_eq!((a.x, b.x), (left, right), "{label}: rule ends");
        }
    });
}

/// Every cell of a grid is one line of text high: the rules are a row of
/// text apart, within a physical pixel, and each row's text fills the cell
/// between the rules above and below it. The delimiter line has no height.
#[test]
fn every_row_of_a_grid_is_one_line_of_text_high() {
    let _metrics = metrics_guard();
    each_grid(|case| {
        let label = &case.label;
        let rules = GridLines::of(&case.frame).rules();
        let header = header_line(case.text);
        let lines = std::iter::once(header).chain(header + 2..header + case.rows);
        let pixel = 1.0 / case.scale + 1e-3;
        assert_eq!(
            row_band(&case.frame, case.text, header + 1).span(),
            0.0,
            "{label}"
        );
        for (line, cell) in lines.zip(rules.windows(2)) {
            let band = row_band(&case.frame, case.text, line);
            assert!(band.span() > 0.0, "{label}: line {line}");
            assert!(
                (band.min - cell[0]).abs() <= pixel && (band.max - cell[1]).abs() <= pixel,
                "{label}: line {line} at {band:?}, cell {cell:?}"
            );
        }
    });
}

/// A click just above the rule under the header lands in the header cell,
/// on or just below it in the first body cell; the caret and an in-cell
/// selection are drawn on their rows.
#[test]
fn clicks_carets_and_selections_land_on_the_rows_beside_the_rule() {
    let _metrics = metrics_guard();
    let (_, text, _) = TABLES[1];
    let header = header_line(text);
    let (head, body) = (
        cells(text, header)[0].clone(),
        cells(text, header + 2)[0].clone(),
    );
    for scale in SCALES {
        let (mut ed, frame) = grid_at(text, scale);
        let rule = GridLines::of(&frame).rules()[1];
        let x = frame.origin.x + glyph_left(&frame.galley, head.start + 1).1;
        for (side, dy, cell) in [
            ("above", -1.0, &head),
            ("on", 0.0, &body),
            ("below", 1.0, &body),
        ] {
            // Apart in time, so no two clicks make a double click.
            for _ in 0..30 {
                let _ = ed.frame(Vec::new());
            }
            ed.click(egui::pos2(x, rule + dy));
            assert!(
                cell.contains(&ed.cursor()),
                "{scale}: a click {side} the rule at {}",
                ed.cursor()
            );
        }
        for (line, cell) in [(header, &head), (header + 2, &body)] {
            let band = row_band(&frame, text, line);
            let caret = caret_rect(&mut ed, cell.start + 1);
            assert!(
                (caret.center().y - band.center()).abs() < 1e-3,
                "{scale}: caret on line {line}: {caret:?} against {band:?}"
            );
            ed.select(cell.start, cell.end);
            let selected = ed.settle();
            let rects = selection_rects(&selected);
            assert_eq!(rects.len(), 1, "{scale}: line {line}");
            assert!(
                (rects[0].center().y - band.center()).abs() < 1e-3,
                "{scale}: selection on line {line}: {:?} against {band:?}",
                rects[0]
            );
        }
    }
}

/// The row tops of a frame.
fn tops(frame: &Frame) -> Vec<f32> {
    frame.galley.rows.iter().map(|row| row.min_y()).collect()
}

/// A selection or a search match over the hidden delimiter row moves no
/// row: its characters stay hidden (a selection across the table is one
/// block over the header and body rows), and a search match there is shown
/// by the rule under the header in the match's colour, the active match's
/// when it is one.
#[test]
fn a_selection_or_search_match_over_the_hidden_row_moves_no_row() {
    let _metrics = metrics_guard();
    each_grid(|mut case| {
        let (label, text) = (&case.label, case.text);
        let header = line_start(text, header_line(text));
        let delimiter = line_start(text, header_line(text) + 1);
        let plain = tops(&case.frame);
        case.ed.select(header + 3, delimiter + 4);
        let selected = case.ed.settle();
        assert_eq!(tops(&selected), plain, "{label}: selected");
        assert_eq!(
            case.ed.parts().unwrap().tables[0].rule_mark,
            None,
            "{label}"
        );
        let rects = selection_rects(&selected);
        assert!(
            rects.iter().all(|rect| rect.height() > 0.0),
            "{label}: {rects:?}"
        );
        case.ed.caret_at(0);
        for active in [None, Some(0)] {
            check_match_on_the_hidden_row(&mut case, delimiter + 1..delimiter + 4, active, &plain);
        }
    });
}

/// A search match over `matched` (on the hidden delimiter row), the active
/// one when `active`, moves no row and marks the rule under the header,
/// once, in its colour.
fn check_match_on_the_hidden_row(
    case: &mut Case,
    matched: std::ops::Range<usize>,
    active: Option<usize>,
    plain: &[f32],
) {
    case.ed.view.search_highlights = crate::app::domain::SearchHighlightState {
        ranges: std::iter::once(matched).collect(),
        active_range_index: active,
    };
    let frame = case.ed.settle();
    let kind = if active.is_some() {
        "active"
    } else {
        "passive"
    };
    let context = format!("{}: a {kind} match", case.label);
    assert_eq!(tops(&frame), plain, "{context}");
    let mark = case.ed.parts().unwrap().tables[0].rule_mark;
    let mark = mark.unwrap_or_else(|| panic!("{context}: no mark"));
    let marked = segments_in(&frame, mark);
    let rule = GridLines::of(&frame).rules()[1];
    assert_eq!(marked.len(), 1, "{context} marks one rule");
    assert!((marked[0] - rule).abs() <= 1.0 / case.scale, "{context}");
}

/// The y of each line segment `frame` painted in `color`.
fn segments_in(frame: &Frame, color: egui::Color32) -> Vec<f32> {
    let mut marked = Vec::new();
    for_each_shape(&frame.output, |shape, _| {
        if let egui::Shape::LineSegment { points, stroke } = shape
            && stroke.color == color
        {
            marked.push(points[0].y);
        }
    });
    marked
}
