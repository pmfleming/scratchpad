//! The pictures of the two rows about new tabs, drawn into the 48 by 32
//! strip of a `miniature_row`: where the New Tab button sits, and where the
//! tab of a new file goes. A list at the left or right side of the window is
//! drawn downwards, in a column 32 wide in the middle of the strip.
use super::egui;
use crate::app::services::settings_store::{NewTabButton, NewTabPlacement};

pub(super) const STRIP: egui::Vec2 = egui::vec2(48.0, 32.0);
const COLUMN_X: f32 = 8.0;

/// Draws at places given from the strip's corner.
struct Strip<'a> {
    painter: &'a egui::Painter,
    origin: egui::Pos2,
    color: egui::Color32,
}

impl<'a> Strip<'a> {
    fn new(painter: &'a egui::Painter, area: egui::Rect, color: egui::Color32) -> Self {
        Self {
            painter,
            origin: area.min,
            color,
        }
    }

    fn rect(&self, [x, y]: [f32; 2], [width, height]: [f32; 2]) -> egui::Rect {
        egui::Rect::from_min_size(self.origin + egui::vec2(x, y), egui::vec2(width, height))
    }

    /// An existing tab.
    fn hollow(&self, min: [f32; 2], size: [f32; 2]) {
        let stroke = egui::Stroke::new(1.0, self.color);
        let rect = self.rect(min, size);
        self.painter
            .rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Inside);
    }

    fn solid(&self, min: [f32; 2], size: [f32; 2]) {
        self.painter
            .rect_filled(self.rect(min, size), 0.0, self.color);
    }

    /// A plus 12 points wide and high around `(x, y)`.
    fn plus(&self, [x, y]: [f32; 2]) {
        self.solid([x - 6.0, y - 1.0], [12.0, 2.0]);
        self.solid([x - 1.0, y - 6.0], [2.0, 12.0]);
    }

    fn stroke(&self, points: &[[f32; 2]]) {
        let stroke = egui::Stroke::new(2.0, self.color);
        let points = points.iter().map(|&[x, y]| self.origin + egui::vec2(x, y));
        self.painter
            .add(egui::Shape::line(points.collect(), stroke));
    }
}

/// The New Tab button as a large plus before or after the tabs. Without it
/// the tabs take its room.
pub(super) fn new_tab_button(
    painter: &egui::Painter,
    area: egui::Rect,
    color: egui::Color32,
    vertical: bool,
    button: NewTabButton,
) {
    let strip = Strip::new(painter, area, color);
    if vertical {
        let (plus, tabs, height) = match button {
            NewTabButton::Start => (Some(7.0), [15.0, 24.0], 7.0),
            NewTabButton::End => (Some(25.0), [1.0, 10.0], 7.0),
            NewTabButton::Hidden => (None, [1.0, 17.0], 14.0),
        };
        for y in tabs {
            strip.hollow([COLUMN_X + 7.0, y], [18.0, height]);
        }
        if let Some(y) = plus {
            strip.plus([COLUMN_X + 16.0, y]);
        }
    } else {
        let (plus, first, pitch, width) = match button {
            NewTabButton::Start => (Some(7.0), 15.0, 11.0, 10.0),
            NewTabButton::End => (Some(41.0), 1.0, 11.0, 10.0),
            NewTabButton::Hidden => (None, 0.0, 16.0, 15.0),
        };
        for index in 0..3 {
            strip.hollow([first + pitch * index as f32, 10.0], [width, 12.0]);
        }
        if let Some(x) = plus {
            strip.plus([x, 16.0]);
        }
    }
}

/// The new file's tab as a solid one an arrow points to, among three hollow
/// ones. A bar marks the active tab.
pub(super) fn new_file_place(
    painter: &egui::Painter,
    area: egui::Rect,
    color: egui::Color32,
    vertical: bool,
    placement: NewTabPlacement,
) {
    let (new, active) = match placement {
        NewTabPlacement::Start => (0, 2),
        NewTabPlacement::End => (3, 1),
        NewTabPlacement::BeforeSelection => (1, 2),
        NewTabPlacement::AfterSelection => (2, 1),
    };
    let strip = Strip::new(painter, area, color);
    for index in 0..4 {
        let step = index as f32;
        let (tab, size, bar, bar_size) = if vertical {
            let y = 1.0 + 8.0 * step;
            let tab = [COLUMN_X + 13.0, y];
            (tab, [11.0, 6.0], [COLUMN_X + 26.0, y], [2.0, 6.0])
        } else {
            let x = 1.0 + 12.0 * step;
            ([x, 13.0], [10.0, 11.0], [x, 26.0], [10.0, 2.0])
        };
        if index == new {
            strip.solid(tab, size);
        } else {
            strip.hollow(tab, size);
        }
        if index == active {
            strip.solid(bar, bar_size);
        }
    }
    let step = new as f32;
    if vertical {
        let (x, y) = (COLUMN_X, 4.0 + 8.0 * step);
        strip.stroke(&[[x + 2.0, y], [x + 10.0, y]]);
        strip.stroke(&[[x + 6.0, y - 3.0], [x + 10.0, y], [x + 6.0, y + 3.0]]);
    } else {
        let x = 6.0 + 12.0 * step;
        strip.stroke(&[[x, 2.0], [x, 10.0]]);
        strip.stroke(&[[x - 4.0, 6.0], [x, 10.0], [x + 4.0, 6.0]]);
    }
}
