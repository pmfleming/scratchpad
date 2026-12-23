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

    /// Points at the tab at height `y` of a column.
    fn arrow_right(&self, y: f32) {
        let x = COLUMN_X;
        self.stroke(&[[x + 2.0, y], [x + 10.0, y]]);
        self.stroke(&[[x + 6.0, y - 3.0], [x + 10.0, y], [x + 6.0, y + 3.0]]);
    }

    /// Points at the tab around `x` of a row.
    fn arrow_down(&self, x: f32) {
        self.stroke(&[[x, 2.0], [x, 10.0]]);
        self.stroke(&[[x - 4.0, 6.0], [x, 10.0], [x + 4.0, 6.0]]);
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
    // The middle of the plus, and the start of each tab and its length, along
    // the list.
    let (plus, tabs, length): (_, &[f32], _) = match (vertical, button) {
        (true, NewTabButton::Start) => (Some(7.0), &[15.0, 24.0], 7.0),
        (true, NewTabButton::End) => (Some(25.0), &[1.0, 10.0], 7.0),
        (true, NewTabButton::Hidden) => (None, &[1.0, 17.0], 14.0),
        (false, NewTabButton::Start) => (Some(7.0), &[15.0, 26.0, 37.0], 10.0),
        (false, NewTabButton::End) => (Some(41.0), &[1.0, 12.0, 23.0], 10.0),
        (false, NewTabButton::Hidden) => (None, &[0.0, 16.0, 32.0], 15.0),
    };
    for &start in tabs {
        if vertical {
            strip.hollow([COLUMN_X + 7.0, start], [18.0, length]);
        } else {
            strip.hollow([start, 10.0], [length, 12.0]);
        }
    }
    if let Some(middle) = plus {
        strip.plus(if vertical {
            [COLUMN_X + 16.0, middle]
        } else {
            [middle, 16.0]
        });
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
    // A tab of the list, and the bar beside it.
    let place = |index: usize| {
        if vertical {
            let y = 1.0 + 8.0 * index as f32;
            let tab = ([COLUMN_X + 13.0, y], [11.0, 6.0]);
            (tab, ([COLUMN_X + 26.0, y], [2.0, 6.0]))
        } else {
            let x = 1.0 + 12.0 * index as f32;
            (([x, 13.0], [10.0, 11.0]), ([x, 26.0], [10.0, 2.0]))
        }
    };
    for index in (0..4).filter(|index| *index != new) {
        let ((min, size), _) = place(index);
        strip.hollow(min, size);
    }
    let ((min, size), _) = place(new);
    strip.solid(min, size);
    let (_, (min, size)) = place(active);
    strip.solid(min, size);
    if vertical {
        strip.arrow_right(4.0 + 8.0 * new as f32);
    } else {
        strip.arrow_down(6.0 + 12.0 * new as f32);
    }
}
