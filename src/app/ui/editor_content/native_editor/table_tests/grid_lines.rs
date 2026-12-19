//! The grid lines painted over a table: where each segment starts and
//! ends, at every scale.
use super::support::{Ed, Frame, SCALES, metrics_guard};
use eframe::egui;

/// Tables in the places that bound their grid: header only, one body row,
/// many rows, on the first line and at the end of the file. Each with the
/// number of its rows.
pub(super) const TABLES: [(&str, &str, usize); 5] = [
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
pub(super) struct GridLines {
    pub(super) vertical: Vec<[egui::Pos2; 2]>,
    pub(super) horizontal: Vec<[egui::Pos2; 2]>,
}

impl GridLines {
    pub(super) fn of(frame: &Frame) -> Self {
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

    /// The top border's y and the bottom border's.
    pub(super) fn borders(&self) -> (f32, f32) {
        let ys = || self.horizontal.iter().map(|[a, _]| a.y);
        (
            ys().fold(f32::INFINITY, f32::min),
            ys().fold(f32::NEG_INFINITY, f32::max),
        )
    }
}

/// True when `value` points is the centre of a physical pixel.
fn on_pixel_centre(value: f32, scale: f32) -> bool {
    let pixels = value * scale - 0.5;
    (pixels - pixels.round()).abs() < 1e-3
}

/// One rule per horizontal line of the grid: the top border, the rule
/// through the delimiter row, one above each body row after the first, and
/// the bottom border.
fn expected_rules(rows: usize) -> usize {
    3 + rows.saturating_sub(3)
}

#[test]
fn grid_lines_sit_on_pixel_centres_and_vertical_lines_end_on_the_borders() {
    let _metrics = metrics_guard();
    for (name, text, rows) in TABLES {
        for scale in SCALES {
            let label = format!("{name} at {scale}");
            let mut ed = Ed::new(text, true);
            ed.ctx.set_pixels_per_point(scale);
            let frame = ed.settle();
            assert!(ed.parts().is_some(), "{label}: a grid");
            let lines = GridLines::of(&frame);
            assert_eq!(lines.vertical.len(), 3, "{label}: a line per pipe");
            assert_eq!(lines.horizontal.len(), expected_rules(rows), "{label}");
            for [a, b] in lines.vertical.iter().chain(&lines.horizontal) {
                for value in [a.x, a.y, b.x, b.y] {
                    assert!(on_pixel_centre(value, scale), "{label}: {a:?} {b:?}");
                }
            }
            let (top, bottom) = lines.borders();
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
