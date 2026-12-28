//! Plan check 4 for grid s: one display row per  line, row tops,
//! the gutter's logical lines, document-offset lookup and the end of the
//! file, at four scales, after resize, zoom and toggling Markdown, and the
//! cache-hit frame.
use super::support::{Ed, Frame, SCALES, line_of, metrics_guard, row_starts};
use crate::app::capacity_metrics::capacity_metrics_snapshot;
use crate::app::ui::scrolling::DisplayRow;
use eframe::egui;

const PROSE: &str = "An opening paragraph that is long enough to wrap across several rows at the narrow test width, before any table.\nShort line.\n";
pub(super) const TABLE: &str = "| Name | Value | Notes |\n|------|------:|-------|\n| alpha | 1 | first |\n| beta | 22 | second |\n| | 3 | |\n";
const AFTER: &str =
    "After the table, another paragraph that wraps over more than one row in the pane.\nlast line";

/// Texts with grid tables in every position a slice can hold one.
pub(super) fn fixtures() -> Vec<(&'static str, String)> {
    let table = TABLE.trim_end_matches('\n');
    vec![
        ("middle", format!("{PROSE}\n{TABLE}\n{AFTER}")),
        ("at_start", format!("{TABLE}\n{AFTER}")),
        ("at_end_newline", format!("{PROSE}\n{TABLE}")),
        ("at_end_no_newline", format!("{PROSE}\n{table}")),
        ("two_tables", format!("{PROSE}\n{TABLE}\n{TABLE}\n{AFTER}")),
        ("only_table", table.to_owned()),
        (
            "crlf",
            format!("{PROSE}\n{TABLE}\n{AFTER}").replace('\n', "\r\n"),
        ),
    ]
}

/// The char starts of the grid-table lines of a fixture (its lines that
/// start with a pipe: the fixtures hold no other).
fn table_line_starts(text: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        if line.starts_with('|') {
            starts.push(start);
        }
        start += line.chars().count() + 1;
    }
    starts
}

/// `text` with every table line replaced by `|x|`: plain text with one row
/// per table line, the reference for row tops.
fn shadow_text(text: &str) -> String {
    text.split('\n')
        .map(|line| if line.starts_with('|') { "|x|" } else { line })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Check 4 on one parted layout, against a plain layout of the shadow text
/// with the same scale, width and font.
pub(super) fn assert_check_4(name: &str, text: &str, ed: &Ed, frame: &Frame) {
    let parts = ed.parts().unwrap_or_else(|| panic!("{name}: no grid"));
    let galley = &frame.galley;
    let chars = text.chars().count();
    assert_eq!(galley.text(), text, "{name}: galley text");
    assert_eq!(
        galley.end().index.0,
        chars,
        "{name}: the galley reaches the end"
    );
    let starts = row_starts(galley);
    let table_lines = table_line_starts(text);
    let geometry_rows: usize = parts.tables.iter().map(|table| table.row_count()).sum();
    assert_eq!(
        geometry_rows,
        table_lines.len(),
        "{name}: every table line is a grid row"
    );
    for line_start in table_lines {
        let row = starts.iter().position(|start| *start == line_start);
        let row = row.unwrap_or_else(|| panic!("{name}: no row starts at {line_start}"));
        assert!(
            galley.rows[row].ends_with_newline || row + 1 == galley.rows.len(),
            "{name}: the table line at {line_start} wrapped"
        );
    }
    let mut shadow = Ed::new(&shadow_text(text), false);
    shadow.ctx.set_pixels_per_point(ed.ctx.pixels_per_point());
    shadow.viewport = ed.viewport;
    shadow.font = ed.font.clone();
    let shadow = shadow.settle();
    let breaks = |galley: &egui::Galley| -> Vec<bool> {
        galley
            .rows
            .iter()
            .map(|row| row.ends_with_newline)
            .collect()
    };
    assert_eq!(breaks(galley), breaks(&shadow.galley), "{name}: row breaks");
    assert_rows_lifted(name, galley, &shadow.galley, &parts);
    assert_snapshot(name, text, ed, frame, &starts);
}

/// Each grid's delimiter row has no height; every other row has the
/// shadow's height and sits where the shadow's does, less the heights of
/// the hidden rows above it, within the rounding of a row's top to a
/// physical pixel; the galley is shorter by them.
fn assert_rows_lifted(
    name: &str,
    galley: &egui::Galley,
    shadow: &egui::Galley,
    parts: &crate::app::domain::PartedLayout,
) {
    let hidden: Vec<usize> = parts
        .tables
        .iter()
        .filter_map(|table| table.hidden_row().map(|row| table.galley_row + row))
        .collect();
    let close = |a: f32, b: f32| (a - b).abs() <= 0.5 / galley.pixels_per_point;
    let mut lifted = 0.0;
    for (row, (placed, plain)) in galley.rows.iter().zip(&shadow.rows).enumerate() {
        let height = if hidden.contains(&row) {
            0.0
        } else {
            plain.rect().height()
        };
        let label = format!("{name}: row {row}");
        assert!(close(placed.rect().height(), height), "{label}'s height");
        assert!(
            close(placed.min_y(), plain.min_y() - lifted),
            "{label}'s top"
        );
        lifted += plain.rect().height() - height;
    }
    let height = shadow.rect.height() - lifted;
    assert!(close(galley.rect.height(), height), "{name}: height");
}

/// The published snapshot (what the gutter and scrolling use) and the
/// document-offset lookup agree with the text.
fn assert_snapshot(name: &str, text: &str, ed: &Ed, frame: &Frame, starts: &[usize]) {
    let snapshot = ed.snapshot();
    assert_eq!(
        snapshot.row_count() as usize,
        frame.galley.rows.len(),
        "{name}"
    );
    for (index, start) in starts.iter().enumerate() {
        let row = DisplayRow(index as u32);
        let line = line_of(text, *start) as u32;
        assert_eq!(
            snapshot.logical_line_for(row),
            Some(line),
            "{name}: row {index}"
        );
        let range = snapshot
            .row_char_range(row)
            .map(|range| range.start as usize);
        assert_eq!(range, Some(*start), "{name}: row {index} start");
        assert_eq!(
            snapshot.row_top(row),
            Some(frame.galley.rows[index].pos.y),
            "{name}"
        );
    }
    for offset in 0..=text.chars().count() {
        let layout = frame
            .galley
            .layout_from_cursor(egui::text::CCursor::new(offset));
        let start = starts[layout.row];
        let end = start + usize::from(frame.galley.rows[layout.row].char_count_excluding_newline());
        assert!((start..=end).contains(&offset), "{name}: offset {offset}");
        let row = snapshot.row_for_char_offset(offset as u32).unwrap();
        let line = snapshot.logical_line_for(row);
        assert_eq!(
            line,
            Some(line_of(text, offset) as u32),
            "{name}: offset {offset}"
        );
    }
}

#[test]
fn parted_layouts_keep_check_4_geometry_at_every_scale() {
    let _metrics = metrics_guard();
    let mut checked = 0;
    for (name, text) in fixtures() {
        for scale in SCALES {
            for (width, size) in [(700.0, 16.0), (520.0, 18.0), (440.0, 12.0)] {
                let label = format!("{name} ppp={scale} width={width} font={size}");
                let mut ed = Ed::new(&text, true);
                ed.ctx.set_pixels_per_point(scale);
                ed.viewport.x = width;
                ed.font = egui::FontId::monospace(size);
                let frame = ed.settle();
                assert_check_4(&label, &text, &ed, &frame);
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 84);
}

/// A grid table wider than the pane (word wrap on) keeps its natural width
/// and the same geometry, on owned and store-bound buffers.
/// The lines of `text` with a delimiter row below them.
fn table_headers(text: &str) -> Vec<usize> {
    let below = text.split('\n').skip(1).enumerate();
    below
        .filter(|(_, line)| line.starts_with('|') && line.contains("--"))
        .map(|(line, _)| line)
        .collect()
}

#[test]
fn wide_tables_keep_check_4_geometry_at_every_scale() {
    let _metrics = metrics_guard();
    for (name, text) in fixtures() {
        for stored in [false, true] {
            for scale in SCALES {
                for width in [120.0, 170.0] {
                    let label = format!("{name} stored={stored} ppp={scale} width={width}");
                    let mut ed = if stored {
                        Ed::stored(&text, true)
                    } else {
                        Ed::new(&text, true)
                    };
                    ed.ctx.set_pixels_per_point(scale);
                    ed.viewport.x = width;
                    ed.keep_wide(table_headers(&text));
                    let frame = ed.settle();
                    let parts = ed.parts().unwrap_or_else(|| panic!("{label}: no grid"));
                    assert!(parts.table_width() > width, "{label}: wider than the pane");
                    assert_check_4(&label, &text, &ed, &frame);
                }
            }
        }
    }
}

#[test]
fn check_4_holds_on_a_store_bound_buffer() {
    let _metrics = metrics_guard();
    for (name, text) in fixtures() {
        let mut ed = Ed::stored(&text, true);
        let frame = ed.settle();
        assert_check_4(name, &text, &ed, &frame);
    }
}

/// One view through resizes, zoom (font size), scale changes and Markdown
/// switched off and on again.
#[test]
fn check_4_holds_after_resize_zoom_scale_and_toggling_markdown() {
    let _metrics = metrics_guard();
    for (name, text) in fixtures() {
        let mut ed = Ed::new(&text, true);
        for scale in SCALES {
            ed.ctx.set_pixels_per_point(scale);
            for (width, size) in [(700.0, 16.0), (500.0, 18.0), (460.0, 22.0), (620.0, 11.0)] {
                ed.viewport.x = width;
                ed.font = egui::FontId::monospace(size);
                let frame = ed.settle();
                assert_check_4(
                    &format!("{name} {scale} {width} {size}"),
                    &text,
                    &ed,
                    &frame,
                );
            }
            ed.set_markdown(false);
            let plain = ed.settle();
            assert!(
                ed.parts().is_none(),
                "{name}: Markdown off shows plain text"
            );
            assert_eq!(plain.galley.job.sections.len(), 1, "{name}");
            ed.set_markdown(true);
            let frame = ed.settle();
            assert_check_4(&format!("{name} {scale} on again"), &text, &ed, &frame);
        }
    }
}

/// The cache-hit frame re-validates the stored parts and joins them again:
/// no layout, no locator call, no measurement, and the same rows.
#[test]
fn a_cache_hit_rejoins_the_stored_parts_without_rebuilding() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    let text = &fixtures()[0].1;
    let mut ed = Ed::new(text, true);
    let first = ed.settle();
    let before = capacity_metrics_snapshot();
    let second = ed.frame(Vec::new());
    let after = capacity_metrics_snapshot();
    assert_eq!(
        after.layout_cache_hit_count - before.layout_cache_hit_count,
        1
    );
    assert_eq!(
        after.layout_cache_miss_count,
        before.layout_cache_miss_count
    );
    assert_eq!(after.markdown_work_since(&before), Vec::new());
    let rows = |frame: &Frame| -> Vec<_> {
        frame
            .galley
            .rows
            .iter()
            .map(|row| {
                let glyphs: Vec<_> = row.glyphs.iter().map(|g| (g.chr, g.pos.x)).collect();
                (row.pos, glyphs, row.ends_with_newline)
            })
            .collect()
    };
    assert_eq!(rows(&first), rows(&second));
    assert_eq!(first.galley.num_vertices, second.galley.num_vertices);
    assert!(ed.parts().is_some());
}

/// With Markdown off nothing Markdown runs, and the galley is the plain one.
#[test]
fn markdown_off_records_no_markdown_work_over_tables() {
    let _metrics = crate::app::capacity_metrics::metrics_test_guard();
    for (name, text) in fixtures() {
        let before = capacity_metrics_snapshot();
        let mut ed = Ed::new(&text, false);
        let frame = ed.settle();
        let after = capacity_metrics_snapshot();
        assert_eq!(after.markdown_work_since(&before), Vec::new(), "{name}");
        assert!(ed.parts().is_none());
        assert_eq!(frame.galley.job.sections.len(), 1, "{name}");
    }
}
