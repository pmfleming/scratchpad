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

    let mut right_to_left = Ed::new(&text(), true);
    right_to_left.right_to_left = true;
    assert_plain("right to left", &mut right_to_left);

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

#[test]
fn a_store_bound_table_crossing_the_slice_is_a_grid_and_a_failed_read_does_not_panic() {
    let _metrics = metrics_guard();
    let body = (0..60).fold(String::new(), |mut rows, row| {
        let _ = writeln!(rows, "| row {row} | value |");
        rows
    });
    let text = format!(
        "{}\n| h | v |\n|---|---|\n{body}\ntail\n",
        "prose\n".repeat(300)
    );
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
    let _metrics = metrics_guard();
    let body = (0..90).fold(String::new(), |mut rows, row| {
        let _ = writeln!(rows, "| row {row} | value |");
        rows
    });
    let text = format!(
        "{}\n| h | v |\n|---|---|\n{body}\ntail\n",
        "prose\n".repeat(300)
    );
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

/// Slices warmed around the view are laid out in parts as the main path
/// lays them out, so scrolling onto them is a cache hit with the same grid.
#[test]
fn warmed_slices_with_tables_match_the_main_path() {
    let _metrics = metrics_guard();
    let block = format!("prose line\n\n{TABLE}\n");
    let text = block.repeat(60);
    let mut ed = Ed::new(&text, true);
    ed.top_line = 150;
    ed.settle();
    ed.top_line = 151;
    ed.settle(); // a miss with a warm cache: neighbours are warmed
    let row = ed.ctx.fonts_mut(|fonts| fonts.row_height(&ed.font));
    let visible = (ed.viewport.y / row).ceil() as usize;
    ed.top_line = 151 + visible;
    let hits = capacity_metrics_snapshot().layout_cache_hit_count;
    let warmed = ed.frame(Vec::new());
    assert!(
        capacity_metrics_snapshot().layout_cache_hit_count > hits,
        "a warmed slice"
    );
    let warmed_parts = ed.parts().unwrap();
    let mut fresh = Ed::new(&text, true);
    fresh.top_line = 151 + visible;
    let built = fresh.settle();
    assert_eq!(warmed.galley.text(), built.galley.text());
    assert_eq!(warmed_parts.tables, fresh.parts().unwrap().tables);
    let rows = |galley: &egui::Galley| -> Vec<_> {
        galley
            .rows
            .iter()
            .map(|row| (row.pos, row.glyphs.len()))
            .collect()
    };
    assert_eq!(rows(&warmed.galley), rows(&built.galley));
}
