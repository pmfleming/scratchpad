use super::{COLUMN_SLACK_PT, Pane, shown};
use crate::app::domain::markdown::TableViews;
use crate::app::ui::editor_content::native_editor::layout::table::measure::{
    ColumnLayout, Extent, Natural,
};

const PANE: Pane = Pane {
    width: 308.0,
    gutter: 0.0,
    font_size: 10.0,
    zoom: 1.0,
    pixels_per_point: 1.0,
    word_wrap: false,
};
/// What a column's step is wider than its text: a pipe and the slack.
const BESIDES: f32 = 4.0 + COLUMN_SLACK_PT;

fn columns(columns: &[(f32, f32)]) -> Natural {
    let extent = |&(width, word): &(f32, f32)| Extent {
        width: width / PANE.font_size,
        word: word / PANE.font_size,
    };
    Natural {
        columns: columns.iter().map(extent).collect(),
        pipe: 4.0 / PANE.font_size,
    }
}

/// Columns with text `widths` wide, of short words.
fn natural(widths: &[f32]) -> Natural {
    columns(&widths.iter().map(|&width| (width, 1.0)).collect::<Vec<_>>())
}

fn widths(layout: &ColumnLayout) -> Vec<f32> {
    let steps = layout.pipe_x.windows(2);
    steps.map(|x| x[1] - x[0] - BESIDES).collect()
}

/// Where the table's last line is.
fn right_line(layout: &ColumnLayout) -> f32 {
    layout.pipe_x.last().unwrap() + layout.line_inset + layout.pipe_growth
}

fn zoomed(zoom: f32, pixels_per_point: f32) -> Pane {
    Pane {
        font_size: PANE.font_size * zoom,
        zoom,
        pixels_per_point,
        word_wrap: true,
        ..PANE
    }
}

#[test]
fn wide_columns_share_what_short_ones_leave() {
    let mut views = TableViews::default();
    views.set_wrap(7, true);
    for (columns, expected) in [
        // It fits: nothing wraps.
        (vec![48.0, 64.0], vec![48.0, 64.0]),
        // 308 less four pipes and the short column, halved.
        (vec![32.0, 960.0, 5040.0], vec![32.0, 127.0, 127.0]),
        // One character each, however many there are.
        (vec![96.0; 40], vec![10.0; 40]),
        (vec![16.0, 960.0], vec![16.0, 276.0]),
    ] {
        let layout = shown(&natural(&columns), views.get(7), PANE);
        assert_eq!(widths(&layout), expected);
        assert_eq!(layout.narrowed, columns != expected);
    }
}

#[test]
fn a_column_gets_what_its_words_need_from_others() {
    let mut views = TableViews::default();
    views.set_wrap(7, true);
    let shown = |of: &[(f32, f32)]| widths(&shown(&columns(of), views.get(7), PANE));
    let long = (960.0, 20.0);
    assert_eq!(shown(&[(960.0, 180.0), long, long]), [181.0, 52.0, 53.0]);
    // Not if they do not all fit: then the longest are cut.
    assert_eq!(
        shown(&[(960.0, 180.0), (960.0, 200.0), long]),
        [132.0, 133.0, 21.0]
    );
    // Nor for a word the user makes a column too narrow for.
    views.set_widths(7, 2, [(0, Some(0.25))]);
    let set = super::shown(&columns(&[(960.0, 180.0), long]), views.get(7), PANE);
    assert_eq!(widths(&set), [71.0, 221.0]);
}

/// Word wrap wraps every table the user did not choose for, with columns
/// that can still be read.
#[test]
fn word_wrap_wraps_what_the_user_left_alone() {
    let pane = zoomed(1.0, 1.0);
    let shown =
        |columns: &[f32], views: &TableViews| widths(&shown(&natural(columns), views.get(7), pane));
    let mut views = TableViews::default();
    assert_eq!(shown(&[48.0, 64.0], &views), [48.0, 64.0]);
    assert_eq!(shown(&[32.0, 960.0, 5040.0], &views), [32.0, 127.0, 127.0]);
    // More columns than can be read there stay as they are.
    let six = [44.0, 44.0, 45.0, 45.0, 45.0, 45.0];
    assert_eq!(shown(&[96.0; 6], &views), six);
    assert_eq!(shown(&[96.0; 7], &views), [96.0; 7]);
    assert_eq!(shown(&[16.0; 40], &views), [16.0; 40]);
    views.set_widths(7, 2, [(0, Some(0.25))]);
    assert_eq!(shown(&[32.0, 960.0], &views), [71.0, 221.0]);
    // The user's choice is what holds.
    views.set_wrap(7, false);
    assert_eq!(shown(&[32.0, 960.0], &views), [71.0, 960.0]);
    views.set_wrap(7, true);
    assert_eq!(shown(&[96.0; 40], &views), [10.0; 40]);
}

#[test]
fn a_set_width_holds_and_the_others_make_room() {
    let mut views = TableViews::default();
    let columns = natural(&[96.0, 960.0, 960.0]);
    views.set_widths(7, 3, [(1, Some(0.25))]);
    let unwrapped = shown(&columns, views.get(7), PANE);
    assert_eq!(widths(&unwrapped), [96.0, 71.0, 960.0]);
    views.set_wrap(7, true);
    let wrapped = shown(&columns, views.get(7), PANE);
    assert_eq!(widths(&wrapped), [96.0, 71.0, 119.0]);
    // Never narrower than a character, and never none.
    views.set_widths(7, 3, [(1, Some(0.0))]);
    assert_eq!(widths(&shown(&columns, views.get(7), PANE))[1], 10.0);
    // Widths of another number of columns are not this table's.
    assert_eq!(views.get(7).unwrap().widths(2), []);
    // A wider column narrows nothing.
    views.reset_widths(7);
    views.set_wrap(7, false);
    views.set_widths(7, 3, [(0, Some(0.7))]);
    assert!(!shown(&columns, views.get(7), PANE).narrowed);
}

/// The zooms of the app, in its smallest steps and some more.
fn zooms() -> impl Iterator<Item = f32> {
    (25..=400).map(|percent| percent as f32 / 100.0)
}

/// Zoomed, a wrapped table keeps the width it has at 100 %, and its columns
/// go from one width to the next.
#[test]
fn zooming_keeps_the_width_of_a_table() {
    let views = TableViews::default();
    for of in [
        vec![(40.0, 20.0), (60.0, 9.0)],
        vec![(150.0, 20.0), (60.0, 9.0), (3.0, 3.0)],
        vec![(30.0, 20.0), (900.0, 12.0), (5000.0, 15.0)],
        vec![(200.0, 18.0); 5],
    ] {
        let natural = columns(&of);
        for pixels_per_point in [1.0, 1.25, 2.0] {
            let at = |zoom| shown(&natural, views.get(7), zoomed(zoom, pixels_per_point));
            let whole = right_line(&at(1.0));
            let mut before = at(0.25);
            for zoom in zooms() {
                let now = at(zoom);
                let case = format!("{of:?} {pixels_per_point} {zoom}");
                let (right, pixel) = (right_line(&now), 1.0 / pixels_per_point);
                let width = now.width();
                let words = of
                    .iter()
                    .map(|(_, word)| (word.max(10.0) + 4.0) * zoom + 4.0);
                let least = words.sum::<f32>() + 4.0 * zoom;
                // Wider only for its words, and never than the pane.
                assert!(width <= PANE.width + 0.01, "{case}: {width}");
                if least < whole {
                    assert!((right - whole).abs() < 0.01, "{case}: {right} {whole}");
                } else {
                    assert!(right >= whole - 0.01, "{case}: {right} {whole}");
                }
                for (was, is) in before.pipe_x.iter().zip(&now.pipe_x) {
                    // A zoom step of 1 % moves no line by more than the text
                    // left of it grows.
                    let most = 0.05 * PANE.width + 3.0 * pixel;
                    assert!((was - is).abs() <= most, "{case}: {was} {is}");
                }
                before = now;
            }
        }
    }
}

/// Not wrapped, a table grows with its text; a set width holds in both.
#[test]
fn a_set_width_holds_when_zooming_and_an_unwrapped_table_grows() {
    let mut views = TableViews::default();
    let natural = natural(&[96.0, 960.0, 960.0]);
    views.set_widths(7, 3, [(1, Some(0.25))]);
    for wraps in [false, true] {
        views.set_wrap(7, wraps);
        for zoom in zooms() {
            let layout = shown(&natural, views.get(7), zoomed(zoom, 1.0));
            let step = layout.pipe_x[2] - layout.pipe_x[1];
            let character = 14.0_f32.mul_add(zoom, COLUMN_SLACK_PT).ceil();
            assert_eq!(step, 77.0_f32.max(character), "{zoom}");
            if wraps {
                assert_eq!(right_line(&layout), 306.0, "{zoom}");
            } else {
                assert!(layout.width() > 960.0 * zoom, "{zoom}");
            }
        }
    }
}

/// A column that gets the width it has, as when its line is dragged a bit,
/// moves no line at any zoom.
#[test]
fn dragging_starts_from_the_widths_shown() {
    for of in [
        vec![(560.0, 30.0), (32.0, 10.0)],
        vec![(150.0, 20.0), (60.0, 9.0), (30.0, 12.0)],
        vec![(400.0, 30.0), (400.0, 30.0), (50.0, 20.0)],
        vec![(50.0, 20.0), (170.0, 20.0)],
    ] {
        let natural = columns(&of);
        for zoom in [0.5, 0.9, 1.0, 1.3, 2.0, 3.0] {
            let pane = zoomed(zoom, 1.0);
            let before = shown(&natural, None, pane);
            let line = |layout: &ColumnLayout, pipe: usize| {
                let last = pipe == of.len();
                layout.pipe_x[pipe] + if last { layout.pipe_growth } else { 0.0 }
            };
            for dragged in 0..of.len() {
                let kept = |column: usize| column <= dragged || before.kept >> column & 1 == 1;
                let share =
                    |column| (line(&before, column + 1) - line(&before, column)) / pane.width;
                let set = (0..of.len()).filter(|column| kept(*column));
                let mut views = TableViews::default();
                views.set_widths(7, of.len(), set.map(|column| (column, Some(share(column)))));
                let after = shown(&natural, views.get(7), pane);
                for pipe in 0..=of.len() {
                    let moved = line(&after, pipe) - line(&before, pipe);
                    assert!(
                        moved.abs() <= 1.0,
                        "{of:?} {zoom} {dragged}: line {pipe} by {moved}"
                    );
                }
            }
        }
    }
}
