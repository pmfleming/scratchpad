//! Through the editor: what stays plain source, a fence opened far above,
//! store-bound buffers and read failures, one locator shared by two views,
//! and warmed slices built as the main path builds them.
use super::geometry::TABLE;
use super::support::{Ed, metrics_guard};
use crate::app::capacity_metrics::capacity_metrics_snapshot;
use crate::app::domain::{
    EditorViewState, SearchReplacementPreview, SearchReplacementPreviewEntry,
};
use eframe::egui;
use std::fmt::Write as _;

fn text() -> String {
    format!("Intro line\n\n{TABLE}\nAfter the table\n")
}

/// The galley Markdown off draws for the same text and settings.
fn plain_sections(ed: &Ed) -> Vec<egui::text::LayoutSection> {
    let mut plain = Ed::new(&ed.buffer.document().piece_tree().extract_text(), false);
    plain.viewport = ed.viewport;
    plain.font = ed.font.clone();
    plain.word_wrap = ed.word_wrap;
    plain.right_to_left = ed.right_to_left;
    plain.buffer.show_control_chars = ed.buffer.show_control_chars;
    plain.settle().galley.job.sections.clone()
}

/// A slice that cannot show a grid is laid out exactly as with Markdown off
/// (the text holds no heading, so there is no colour either).
fn assert_plain(name: &str, ed: &mut Ed) {
    let frame = ed.settle();
    assert!(ed.parts().is_none(), "{name}: a grid");
    assert_eq!(frame.galley.job.sections, plain_sections(ed), "{name}");
}

#[test]
fn slices_that_cannot_show_a_grid_stay_plain_source() {
    let _metrics = metrics_guard();
    let mut ed = Ed::new(&text(), true);
    ed.settle();
    assert!(ed.parts().is_some(), "the control case is a grid");

    // A table wider than the pane keeps its natural width (the canvas
    // widens), with word wrap on or off.
    for word_wrap in [true, false] {
        let mut narrow = Ed::new(&text(), true);
        narrow.viewport.x = 150.0;
        narrow.word_wrap = word_wrap;
        narrow.settle();
        let parts = narrow.parts().expect("a grid wider than the pane");
        assert!(parts.table_width() > 150.0, "word wrap {word_wrap}");
    }

    // Right to left, a grid too; one wider than the wrap width stays plain.
    let mut right_to_left = Ed::new(&text(), true);
    right_to_left.right_to_left = true;
    right_to_left.settle();
    assert!(right_to_left.parts().is_some(), "right to left: a grid");
    right_to_left.viewport.x = 150.0;
    assert_plain("right to left, wider than the pane", &mut right_to_left);

    let mut control = Ed::new(&text(), true);
    control.buffer.show_control_chars = true;
    assert_plain("control characters shown", &mut control);

    let mut preview = Ed::new(&text(), true);
    preview.view.search_replacement_preview = Some(SearchReplacementPreview::new(vec![
        SearchReplacementPreviewEntry {
            range: 14..18,
            replacement: "Nom".to_owned(),
        },
    ]));
    preview.settle();
    assert!(preview.parts().is_none(), "a replace preview in the slice");

    let ragged = format!("Intro\n\n{TABLE}| x | y | z | w |\n");
    assert_plain("ragged", &mut Ed::new(&ragged, true));
    let no_outer = "a | b\n---|---\n1 | 2\n";
    assert_plain("no outer pipes", &mut Ed::new(no_outer, true));
}

#[test]
fn a_pipe_table_inside_a_fence_opened_thousands_of_lines_earlier_is_not_a_grid() {
    let _metrics = metrics_guard();
    let mut text = String::from("```\n");
    for line in 0..5_000 {
        let _ = writeln!(text, "code line {line}");
    }
    let _ = write!(text, "\n{TABLE}\n");
    for mut ed in [Ed::new(&text, true), Ed::stored(&text, true)] {
        ed.top_line = 5_000;
        let frame = ed.settle();
        assert!(frame.galley.text().contains("| alpha | 1 | first |"));
        assert!(ed.parts().is_none());
    }
}

/// 300 prose lines, then a table of `rows` body rows from line 301, then a
/// tail line.
fn crossing_table(rows: usize) -> String {
    let body = (0..rows).fold(String::new(), |mut text, row| {
        let _ = writeln!(text, "| row {row} | value |");
        text
    });
    let prose = "prose\n".repeat(300);
    format!("{prose}\n| h | v |\n|---|---|\n{body}\ntail\n")
}

#[test]
fn a_store_bound_table_crossing_the_slice_is_a_grid_and_a_failed_read_does_not_panic() {
    let _metrics = metrics_guard();
    let text = crossing_table(60);
    let mut ed = Ed::stored(&text, true);
    ed.top_line = 330;
    ed.settle();
    let parts = ed.parts().unwrap();
    assert_eq!(parts.tables.len(), 1);
    assert_eq!(parts.tables[0].first_line, 301);
    assert_eq!(parts.tables[0].table_rows, 62);

    let mut failing = Ed::stored(&text, true);
    failing.top_line = 330;
    failing
        .buffer
        .document()
        .piece_tree()
        .inject_read_failure_for_test();
    let _ = failing.frame(Vec::new());
    assert!(failing.parts().is_none());
}

/// Two views of one buffer share the document's locator: the second view
/// reads nothing beyond its slice.
#[test]
fn two_views_share_one_locator() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let text = crossing_table(90);
    let mut ed = Ed::stored(&text, true);
    ed.top_line = 320;
    let before = capacity_metrics_snapshot();
    ed.settle();
    let first = capacity_metrics_snapshot();
    assert!(first.markdown_read_beyond_slice_count > before.markdown_read_beyond_slice_count);
    let mut second = EditorViewState::new(ed.buffer.id);
    std::mem::swap(&mut ed.view, &mut second);
    ed.settle();
    let after = capacity_metrics_snapshot();
    assert!(ed.parts().is_some());
    assert_eq!(
        after.markdown_read_beyond_slice_count, first.markdown_read_beyond_slice_count,
        "the second view found the table in the shared locator"
    );
    assert!(after.markdown_table_locator_call_count > first.markdown_table_locator_call_count);
}

/// Slices around the view that hold a grid table are not warmed (their
/// first layout is the costly one): scrolling onto one lays it out then,
/// with its grids.
#[test]
fn slices_with_tables_are_laid_out_when_shown_not_warmed() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let block = format!("prose line\n\n{TABLE}\n");
    let text = block.repeat(60);
    let mut ed = Ed::new(&text, true);
    ed.top_line = 150;
    ed.settle();
    ed.top_line = 151;
    ed.settle(); // a miss with a warm cache: neighbours would be warmed
    let row = ed.ctx.fonts_mut(|fonts| fonts.row_height(&ed.font));
    let visible = (ed.viewport.y / row).ceil() as usize;
    ed.top_line = 151 + visible;
    let misses = capacity_metrics_snapshot().layout_cache_miss_count;
    let shown = ed.frame(Vec::new());
    assert!(
        capacity_metrics_snapshot().layout_cache_miss_count > misses,
        "laid out when shown, not warmed"
    );
    assert!(ed.parts().is_some_and(|parts| !parts.tables.is_empty()));
    assert!(shown.galley.rows.len() > visible / 2);
}
