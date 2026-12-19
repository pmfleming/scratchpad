//! Grid tables in right-to-left reading order: right-aligned as a block
//! with the text around them, columns in source order, the same geometry
//! as left to right, and plain text when wider than the wrap width.
use super::geometry::{assert_check_4, fixtures};
use super::support::{Ed, SCALES, char_index, metrics_guard, pipe_columns};
use crate::app::capacity_metrics::capacity_metrics_snapshot;
use eframe::egui;

/// The x of each row's right edge, and whether the row is a table row.
fn right_edges(galley: &egui::Galley) -> Vec<(f32, bool)> {
    galley
        .rows
        .iter()
        .map(|row| {
            let table = row.glyphs.first().is_some_and(|glyph| glyph.chr == '|');
            (row.pos.x + row.size.x, table)
        })
        .collect()
}

/// Every table row of `ed`'s grids starts at the same x, every pipe is in
/// its column, and every row (table or text) ends at the same right edge,
/// within half a physical pixel.
fn assert_right_aligned(label: &str, ed: &Ed, galley: &egui::Galley) {
    let half_pixel = 0.5 / galley.pixels_per_point + 1e-3;
    let parts = ed.parts().unwrap_or_else(|| panic!("{label}: a grid"));
    for table in &parts.tables {
        let rows = &galley.rows[table.galley_row..table.galley_row + table.row_count()];
        let origin = rows[0].pos.x;
        assert!(origin < 0.0, "{label}: right-aligned rows end at x = 0");
        assert!(
            rows.iter().all(|row| row.pos.x == origin),
            "{label}: one origin"
        );
    }
    let columns = pipe_columns(galley);
    for row in &columns {
        for (x, first) in row.iter().zip(&columns[0]) {
            assert!((x - first).abs() <= half_pixel, "{label}: pipes {row:?}");
        }
    }
    for (index, (right, table)) in right_edges(galley).into_iter().enumerate() {
        assert!(
            right.abs() <= half_pixel,
            "{label}: row {index} (table {table}) ends at {right}"
        );
    }
}

#[test]
fn right_to_left_grids_end_where_the_text_ends_with_check_4_geometry() {
    let _metrics = metrics_guard();
    for (name, text) in fixtures() {
        for scale in SCALES {
            let label = format!("{name} at {scale}");
            let mut ed = Ed::new(&text, true);
            ed.right_to_left = true;
            ed.ctx.set_pixels_per_point(scale);
            let frame = ed.settle();
            assert_right_aligned(&label, &ed, &frame.galley);
            assert_check_4(&label, &text, &ed, &frame);
        }
    }
}

/// Left to right, right to left and back: a grid each time, laid out for
/// the reading order it is drawn in (no row is reused from the other).
#[test]
fn switching_the_reading_order_keeps_the_grid() {
    let _metrics = metrics_guard();
    let text = &fixtures()[0].1;
    let mut ed = Ed::new(text, true);
    for right_to_left in [false, true, false, true] {
        ed.right_to_left = right_to_left;
        let frame = ed.settle();
        let label = format!("right to left {right_to_left}");
        let parts = ed.parts().unwrap_or_else(|| panic!("{label}: a grid"));
        let drawn = ed.view.drawn_grids.as_ref().map(|(_, drawn)| drawn);
        assert!(
            drawn.is_some_and(|drawn| std::sync::Arc::ptr_eq(drawn, &parts)),
            "{label}: drawn"
        );
        let first = &frame.galley.rows[parts.tables[0].galley_row];
        if right_to_left {
            assert_right_aligned(&label, &ed, &frame.galley);
        } else {
            assert_eq!(first.pos.x, 0.0, "{label}");
        }
        assert_eq!(ed.text(), *text, "{label}: no character is added");
    }
}

/// With word wrap on, a table wider than the wrap width stays plain text,
/// final: cached, no frame asked for; with word wrap off it is a grid.
#[test]
fn a_right_to_left_table_wider_than_the_wrap_width_stays_plain_text() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let text = &fixtures()[0].1;
    for word_wrap in [true, false] {
        let label = format!("word wrap {word_wrap}");
        let mut ed = Ed::new(text, true);
        ed.right_to_left = true;
        ed.word_wrap = word_wrap;
        ed.viewport.x = 150.0;
        ed.settle();
        assert_eq!(ed.parts().is_none(), word_wrap, "{label}: plain");
        let before = capacity_metrics_snapshot();
        let frame = ed.frame(Vec::new());
        let after = capacity_metrics_snapshot();
        assert_eq!(
            after.layout_cache_miss_count, before.layout_cache_miss_count,
            "{label}: cached"
        );
        let repaint = frame
            .output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .is_some_and(|viewport| viewport.repaint_delay.is_zero());
        assert!(!repaint, "{label}: no frame asked for");
    }
}

/// Hebrew and Arabic cells with digits and Latin, in either reading order:
/// the text is shown and kept byte for byte, and a grid is drawn while
/// egui lays one glyph out per char. It does not for a cell that starts
/// with a right-to-left letter: egui 0.38.1 shapes that run right to left
/// and emits more glyphs than chars (" שם " gives seven), so the pipes
/// are not where the columns put them and the table stays plain text.
#[test]
fn cells_in_right_to_left_scripts_keep_their_bytes() {
    let _metrics = metrics_guard();
    let cases = [
        (
            "Intro\n\n| Name | Value |\n|---|---|\n| abc שלום 42 | xyz مرحبا 7 |\n\nAfter",
            true,
        ),
        (
            "Intro\n\n| שם | Value |\n|---|---|\n| שלום 42 abc | مرحبا 7 xyz |\n\nAfter",
            false,
        ),
    ];
    let directions = cases
        .into_iter()
        .flat_map(|(text, grid)| [false, true].map(|right_to_left| (text, grid, right_to_left)));
    for (text, grid, right_to_left) in directions {
        let label = format!("{text:?}, right to left {right_to_left}");
        let mut ed = Ed::new(text, true);
        ed.right_to_left = right_to_left;
        let frame = ed.settle();
        assert_eq!(ed.parts().is_some(), grid, "{label}: a grid");
        assert_eq!(frame.galley.text(), text, "{label}: shown as written");
        if grid {
            ed.caret_at(char_index(text, "Value"));
            ed.press(&[egui::Key::Tab]);
        }
        assert_eq!(ed.text(), text, "{label}: bytes kept");
    }
}
