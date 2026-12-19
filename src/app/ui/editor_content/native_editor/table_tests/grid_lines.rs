//! The grid lines painted over a table, at every scale, and the header and
//! first body row, whose text sits in the middle of their cells: where it
//! is drawn, where clicks land, the caret and selection over it, and a
//! selection that shows the delimiter row.
use super::support::{
    Ed, Frame, SCALES, caret_rect, cells, char_index, line_of, metrics_guard, selection_rects,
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
        fn visit(shape: &egui::Shape, out: &mut Vec<[egui::Pos2; 2]>) {
            match shape {
                egui::Shape::LineSegment { points, stroke } if stroke.color.a() < u8::MAX => {
                    out.push(*points);
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| visit(shape, out)),
                _ => {}
            }
        }
        let mut segments = Vec::new();
        for clipped in &frame.output.shapes {
            visit(&clipped.shape, &mut segments);
        }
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

/// One rule per horizontal line of the grid: the top border, the rule
/// under the header (none when the header is the only row: the bottom
/// border closes its cell), one above each body row after the first, and
/// the bottom border.
fn expected_rules(rows: usize) -> usize {
    if rows == 2 { 2 } else { rows }
}

/// A settled grid of `text` at `scale`, and its frame.
fn grid_at(text: &str, scale: f32) -> (Ed, Frame) {
    let mut ed = Ed::new(text, true);
    ed.ctx.set_pixels_per_point(scale);
    let frame = ed.settle();
    assert!(ed.parts().is_some(), "a grid");
    (ed, frame)
}

/// The screen y range of the row of `text`'s line `line`.
fn row_band(frame: &Frame, text: &str, line: usize) -> egui::Rangef {
    let start = super::support::line_start(text, line);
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
    for (name, text, rows) in TABLES {
        for scale in SCALES {
            let label = format!("{name} at {scale}");
            let (_ed, frame) = grid_at(text, scale);
            let lines = GridLines::of(&frame);
            assert_eq!(lines.vertical.len(), 3, "{label}: a line per pipe");
            assert_eq!(lines.horizontal.len(), expected_rules(rows), "{label}");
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
        }
    }
}

/// The header's text is in the middle of the cell from the top border to
/// the rule under it (to the bottom border with no body rows), the first
/// body row's from that rule to the next line, within half a physical pixel.
#[test]
fn the_header_and_first_body_row_are_centred_in_their_cells() {
    let _metrics = metrics_guard();
    for (name, text, rows) in TABLES {
        for scale in SCALES {
            let label = format!("{name} at {scale}");
            let (_ed, frame) = grid_at(text, scale);
            let rules = GridLines::of(&frame).rules();
            let header = header_line(text);
            let mut cells = vec![(header, rules[0], rules[1])];
            if rows > 2 {
                cells.push((header + 2, rules[1], rules[2]));
            }
            for (line, top, bottom) in cells {
                let text_centre = row_band(&frame, text, line).center();
                let cell_centre = f32::midpoint(top, bottom);
                assert!(
                    (text_centre - cell_centre).abs() <= 0.5 / scale + 1e-3,
                    "{label}: line {line} at {text_centre}, cell {top}..{bottom}"
                );
            }
        }
    }
}

/// A click just above the rule under the header lands in the header cell,
/// just below it in the first body cell; the caret and an in-cell
/// selection are drawn on the moved text.
#[test]
fn clicks_carets_and_selections_follow_the_centred_rows() {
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
        let x = frame.origin.x + super::support::glyph_left(&frame.galley, head.start + 1).1;
        for (side, dy, cell) in [("above", -1.0, &head), ("below", 1.0, &body)] {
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

/// A selection over the delimiter row shows its characters: the header
/// and first body row then stay where they were laid out, not over them,
/// and are centred again once the selection leaves it.
#[test]
fn a_selection_that_shows_the_delimiter_row_keeps_the_rows_off_it() {
    let _metrics = metrics_guard();
    for (name, text, rows) in TABLES {
        let header = header_line(text);
        let delimiter = super::support::line_start(text, header + 1);
        for scale in SCALES {
            let label = format!("{name} at {scale}");
            let (mut ed, _) = grid_at(text, scale);
            ed.select(delimiter + 1, delimiter + 4);
            let frame = ed.settle();
            assert!(!ed.parts().unwrap().tables[0].balanced, "{label}");
            // Rows laid out one under the other overlap by less than the
            // pixel their tops are rounded to.
            let pixel = 1.0 / scale;
            let shown = row_band(&frame, text, header + 1);
            assert!(
                row_band(&frame, text, header).max <= shown.min + pixel,
                "{label}"
            );
            if rows > 2 {
                let body = row_band(&frame, text, header + 2);
                assert!(shown.max <= body.min + pixel, "{label}");
            }
            ed.caret_at(delimiter - 2);
            ed.settle();
            assert!(
                ed.parts().unwrap().tables[0].balanced,
                "{label}: centred again"
            );
        }
    }
}
