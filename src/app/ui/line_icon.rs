//! Icons made of a few lines and rectangles, for what the icon font has no
//! glyph for. Each is drawn in a 16 by 16 box and scaled from there.
use eframe::egui::{self, emath::GuiRounding as _};

const BOX: f32 = 16.0;

/// One stroke of an icon, in the units of its box.
#[derive(Clone, Copy, Debug)]
enum Part {
    Line {
        from: [f32; 2],
        to: [f32; 2],
        width: f32,
    },
    /// A rectangle's outline: its corner, size and stroke width.
    Frame {
        min: [f32; 2],
        size: [f32; 2],
        width: f32,
    },
}

#[derive(Debug)]
pub(crate) struct LineIcon {
    parts: &'static [Part],
}

/// The pane beside another one, and the divider between them.
const PANES: Part = Part::Frame {
    min: [1.0, 2.5],
    size: [14.0, 11.0],
    width: 1.0,
};
const DIVIDER: Part = Part::Line {
    from: [5.0, 3.0],
    to: [5.0, 13.0],
    width: 1.0,
};
const STRIKE: Part = Part::Line {
    from: [7.0, 11.0],
    to: [13.0, 5.0],
    width: 1.5,
};
const SECOND_STRIKE: Part = Part::Line {
    from: [7.0, 5.0],
    to: [13.0, 11.0],
    width: 1.5,
};

/// One of two panes struck through: it goes, its file stays open.
pub(crate) const CLOSE_PANE: LineIcon = LineIcon {
    parts: &[PANES, DIVIDER, STRIKE],
};
/// One of two panes crossed out: it goes, and its file with it.
pub(crate) const CLOSE_PANE_AND_FILE: LineIcon = LineIcon {
    parts: &[PANES, DIVIDER, STRIKE, SECOND_STRIKE],
};

impl LineIcon {
    /// Draws the icon `size` points wide and high around `center`.
    pub(crate) fn paint(
        &self,
        painter: &egui::Painter,
        center: egui::Pos2,
        size: f32,
        color: egui::Color32,
    ) {
        let scale = size / BOX;
        let pixel = 1.0 / painter.pixels_per_point();
        let origin = (center - egui::Vec2::splat(size * 0.5)).round_to_pixels(1.0 / pixel);
        let at = |[x, y]: [f32; 2]| origin + egui::vec2(x, y) * scale;
        let stroke = |width: f32| egui::Stroke::new((width * scale).max(pixel), color);
        for part in self.parts {
            match *part {
                Part::Line { from, to, width } => {
                    painter.line_segment([at(from), at(to)], stroke(width));
                }
                Part::Frame {
                    min,
                    size: [width, height],
                    width: line,
                } => {
                    let rect =
                        egui::Rect::from_min_size(at(min), egui::vec2(width, height) * scale);
                    let kind = egui::StrokeKind::Middle;
                    painter.rect_stroke(rect, egui::CornerRadius::ZERO, stroke(line), kind);
                }
            }
        }
    }
}

/// A menu row's icon.
#[derive(Clone, Copy, Debug)]
pub(crate) enum MenuIcon<'a> {
    /// A glyph of the icon font.
    Glyph(&'a str),
    Lines(&'static LineIcon),
}

impl<'a> From<&'a str> for MenuIcon<'a> {
    fn from(glyph: &'a str) -> Self {
        Self::Glyph(glyph)
    }
}
