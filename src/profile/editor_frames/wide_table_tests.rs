//! A grid table wider than the pane and not wrapped, with word wrap on for
//! the text (Markdown on), driven through the whole app: the canvas widens to
//! the table while ordinary text keeps wrapping at the pane's width, the editor scrolls sideways,
//! the caret is revealed horizontally, and the canvas does not shrink while
//! the view is scrolled sideways (no snap to x = 0).
use super::canvas_support::{
    Canvas, assert_caret_visible, buffer, canvas, caret, drawn_galley, harness_with,
    harness_with_tab, key, place_caret, rows, settle, snapshot, tab_with, type_text, view, wheel,
    wrap_width,
};
use super::{EditorFrameHarness, PROSE_PARAGRAPH, TableShape};
use crate::app::capacity_metrics::capacity_metrics_snapshot;
use crate::app::domain::WorkspaceTab;
use crate::app::domain::markdown::{GridRow, SavedTables, cell_content};
use crate::app::ui::scrolling::DisplaySnapshot;
use eframe::egui::{self, Key, Modifiers};
use std::ops::Range;

/// Paragraphs before and after the table; each is three lines.
const PARAGRAPHS: usize = 40;
/// Document line of the table's header row.
const TABLE_LINE: usize = PARAGRAPHS * 3;
const SHAPE: TableShape = TableShape::Wide40Cols8;
const DOWN: egui::Vec2 = egui::vec2(0.0, -96.0);
const UP: egui::Vec2 = egui::vec2(0.0, 96.0);

fn metrics_lock() -> crate::app::capacity_metrics::MetricsTestGuard {
    crate::app::capacity_metrics::markdown_work_guard()
}

/// Wrapped prose, the wide table at the caps, then more prose.
fn wide_text() -> String {
    let mut text = PROSE_PARAGRAPH.repeat(PARAGRAPHS);
    text.push_str(&SHAPE.table());
    text.push('\n');
    text.push_str(&PROSE_PARAGRAPH.repeat(PARAGRAPHS));
    text
}

/// `tab` with word wrap on, but not for the table with its header on line
/// `line`.
fn wrap_text_only(mut tab: WorkspaceTab, line: usize, markdown: bool) -> EditorFrameHarness {
    tab.active_buffer_mut().tables = Some(SavedTables::wrapping(line, false));
    harness_with_tab(tab, markdown, |app| {
        app.state.app_settings.editor.word_wrap = true;
    })
}

fn wide_harness(markdown: bool) -> EditorFrameHarness {
    let tab = tab_with(&wide_text(), markdown);
    let mut harness = wrap_text_only(tab, TABLE_LINE, markdown);
    settle(&mut harness, 5);
    harness
}

/// Document chars of the content of cell `column` of table row `row`.
fn cell(harness: &EditorFrameHarness, row: usize, column: usize) -> Range<usize> {
    let text = buffer(harness).text();
    let line = TABLE_LINE + row;
    let start: usize = text
        .split('\n')
        .take(line)
        .map(|line| line.chars().count() + 1)
        .sum();
    let source = text.split('\n').nth(line).expect("table row");
    let parsed = GridRow::parse(source).expect("a strict row");
    let content = cell_content(&parsed, column).expect("cell");
    start + content.start..start + content.end
}

fn table_in_slice(harness: &EditorFrameHarness) -> bool {
    view(harness).drawn_grids.is_some()
}

/// Wheels down until the canvas widens, checking the view never moves up,
/// then lets egui's smoothed wheel delta run out. Returns the snapshots of
/// the last frame before the canvas widened and of the frame it widened.
fn scroll_until_wide(harness: &mut EditorFrameHarness) -> (DisplaySnapshot, DisplaySnapshot) {
    let mut last_y = canvas(harness).y;
    let mut before = snapshot(harness);
    for _ in 0..400 {
        wheel(harness, DOWN);
        let now = canvas(harness);
        assert!(now.y >= last_y, "scrolling down never moves up");
        last_y = now.y;
        if !now.is_pane_width() {
            let widened = snapshot(harness);
            settle(harness, 240);
            assert!(table_in_slice(harness), "the table is still in the slice");
            return (before, widened);
        }
        before = snapshot(harness);
    }
    panic!("the canvas did not widen: {:?}", canvas(harness));
}

/// Checks every non-table row of the drawn galley fits `wrap`; returns the
/// text and table row counts and the widest table row.
fn text_rows_fit(harness: &EditorFrameHarness, wrap: f32) -> (usize, usize, f32) {
    let (galley, _) = drawn_galley(harness);
    let (mut text_rows, mut table_rows, mut widest) = (0, 0, 0.0_f32);
    for row in &galley.rows {
        if row.glyphs.first().is_some_and(|glyph| glyph.chr == '|') {
            table_rows += 1;
            widest = widest.max(row.rect().width());
        } else {
            text_rows += 1;
            let width = row.rect().width();
            assert!(
                width <= wrap + 0.5,
                "a text row is {width} wide, wrap {wrap}"
            );
        }
    }
    (text_rows, table_rows, widest)
}

/// Where rows break is the same in both snapshots over the text both hold.
fn assert_same_breaks(before: &DisplaySnapshot, after: &DisplaySnapshot, context: &str) {
    let ranges = |snapshot: &DisplaySnapshot| -> Vec<Range<u32>> {
        rows(snapshot).into_iter().filter_map(|row| row.0).collect()
    };
    let (before, after) = (ranges(before), ranges(after));
    let start = before[0].start.max(after[0].start);
    let end = before
        .last()
        .expect("rows")
        .end
        .min(after.last().expect("rows").end);
    let common = |ranges: &[Range<u32>]| -> Vec<Range<u32>> {
        ranges
            .iter()
            .filter(|range| range.start >= start && range.end < end)
            .cloned()
            .collect()
    };
    assert!(start < end, "{context}: the snapshots overlap");
    assert_eq!(common(&before), common(&after), "{context}: rows reflowed");
}

#[test]
fn a_wide_table_widens_the_canvas_while_text_keeps_wrapping_at_the_pane() {
    let _lock = metrics_lock();
    let mut harness = wide_harness(true);
    let top = canvas(&harness);
    let wrap = wrap_width(&harness);
    let top_rows = rows(&snapshot(&harness));
    assert!(top.is_pane_width() && top.x == 0.0, "{top:?}");
    let (before, widened) = scroll_until_wide(&mut harness);
    let wide = canvas(&harness);
    assert!(wide.height < top.height, "the horizontal scrollbar shows");
    assert!(table_in_slice(&harness));
    assert_eq!(
        wrap_width(&harness),
        wrap,
        "the wrap width stays the pane's"
    );
    let (text_rows, table_rows, widest) = text_rows_fit(&harness, wrap);
    assert!(text_rows > 0 && table_rows > 0);
    assert!(widest > wide.viewport, "the table is wider than the pane");
    // The scroll content also holds the line-number gutter.
    assert!(
        wide.width >= widest && wide.width - widest < 80.0,
        "{wide:?} {widest}"
    );
    assert_same_breaks(&before, &widened, "the table entered");

    let at_wide = rows(&snapshot(&harness));
    wheel(&mut harness, egui::vec2(-400.0, 0.0));
    settle(&mut harness, 10);
    let sideways = canvas(&harness);
    assert!(
        sideways.x > 100.0,
        "the editor scrolls sideways: {sideways:?}"
    );
    assert!(sideways.x <= sideways.width - sideways.viewport + 0.5);
    assert_eq!(sideways.y, wide.y);
    assert_eq!(wrap_width(&harness), wrap);
    assert_eq!(rows(&snapshot(&harness)), at_wide, "no reflow sideways");
    let _ = text_rows_fit(&harness, wrap);
    wheel(&mut harness, egui::vec2(4000.0, 0.0));
    settle(&mut harness, 240);
    assert_eq!(canvas(&harness).x, 0.0);

    let mut last_y = canvas(&harness).y;
    while canvas(&harness).y > 0.0 {
        wheel(&mut harness, UP);
        let now = canvas(&harness);
        assert!(now.y <= last_y, "scrolling up never moves down");
        last_y = now.y;
    }
    settle(&mut harness, 10);
    let back = canvas(&harness);
    assert!(back.is_pane_width() && back.x == 0.0, "{back:?}");
    assert_eq!(back.height, top.height, "the horizontal scrollbar is gone");
    assert_eq!(rows(&snapshot(&harness)), top_rows, "no reflow at the top");
}

/// The caret is revealed when it moves into a cell off-screen: placed
/// there, by Home and End, by Tab and Shift+Tab between cells, by typing
/// and by Up and Down; going back to the first cell returns to x = 0. The
/// table's editing rules still hold.
#[test]
fn the_caret_is_revealed_in_off_screen_cells_and_the_table_rules_hold() {
    let _lock = metrics_lock();
    let mut harness = wide_harness(true);
    // From the top of the document, with the table out of the slice: the
    // slice moves to the caret, the canvas widens and the caret is revealed.
    assert!(!table_in_slice(&harness));
    let last = SHAPE.dimensions().1 - 1;
    let target = cell(&harness, 5, last);
    place_caret(&mut harness, target.end);
    settle(&mut harness, 30);
    assert!(canvas(&harness).x > 100.0, "{:?}", canvas(&harness));
    assert_caret_visible(&harness, "placed in the last cell");
    let none = Modifiers::NONE;
    let steps: [(&str, Key, Modifiers); 4] = [
        ("Home", Key::Home, none),
        ("End", Key::End, none),
        ("Down", Key::ArrowDown, none),
        ("Up", Key::ArrowUp, none),
    ];
    for (name, key_pressed, modifiers) in steps {
        key(&mut harness, key_pressed, modifiers);
        settle(&mut harness, 30);
        assert_caret_visible(&harness, name);
    }
    for _ in 0..last {
        key(&mut harness, Key::Tab, Modifiers::SHIFT);
        settle(&mut harness, 10);
        assert_caret_visible(&harness, "Shift+Tab");
    }
    assert_eq!(caret(&harness), cell(&harness, 5, 0).end);
    // Home in the first cell scrolls left, and since the cell fits with
    // the view at the start, the view returns to x = 0.
    key(&mut harness, Key::Home, none);
    settle(&mut harness, 10);
    assert_eq!(caret(&harness), cell(&harness, 5, 0).start);
    assert_eq!(canvas(&harness).x, 0.0, "the first cell fits at the start");
    for _ in 0..last {
        key(&mut harness, Key::Tab, none);
        settle(&mut harness, 10);
        assert_caret_visible(&harness, "Tab");
    }
    assert_eq!(caret(&harness), cell(&harness, 5, last).end);

    // Typing replaces the selected content; a typed pipe is escaped.
    type_text(&mut harness, "x|y");
    settle(&mut harness, 30);
    assert_caret_visible(&harness, "typing");
    assert_eq!(buffer(&harness).text().matches("x\\|y").count(), 1);
    let typed = buffer(&harness).text();
    // Home goes to the content; Left to the cell's start, after its pipe.
    key(&mut harness, Key::Home, none);
    key(&mut harness, Key::ArrowLeft, none);
    key(&mut harness, Key::Backspace, none);
    settle(&mut harness, 10);
    assert_eq!(
        buffer(&harness).text(),
        typed,
        "Backspace stops at the cell"
    );
    assert_caret_visible(&harness, "Backspace refused");
    assert!(table_in_slice(&harness), "still a grid");
}

/// D5: once scrolled sideways, the canvas keeps its width when the wide
/// table leaves the laid-out slice, so the view does not snap to x = 0; it
/// returns to the pane's width once x is back at 0, by scrolling back or by
/// moving the caret into wrapped text.
#[test]
fn the_canvas_does_not_shrink_while_scrolled_sideways() {
    let _lock = metrics_lock();
    let mut harness = wide_harness(true);
    let wrap = wrap_width(&harness);
    for back_to_start in ["scrolling back", "a caret in the text"] {
        let _ = scroll_until_wide(&mut harness);
        wheel(&mut harness, egui::vec2(-500.0, 0.0));
        settle(&mut harness, 240);
        let sideways = canvas(&harness);
        assert!(sideways.x > 100.0, "{sideways:?}");
        let mut left_slice = false;
        for _ in 0..400 {
            wheel(&mut harness, UP);
            let now = canvas(&harness);
            assert_eq!(now.x, sideways.x, "{back_to_start}: no snap");
            assert_eq!(now.width, sideways.width, "{back_to_start}: kept");
            if !table_in_slice(&harness) {
                left_slice = true;
                break;
            }
        }
        assert!(left_slice, "the table left the slice");
        settle(&mut harness, 10);
        let kept = canvas(&harness);
        assert_eq!((kept.x, kept.width), (sideways.x, sideways.width));
        assert_eq!(wrap_width(&harness), wrap);
        let _ = text_rows_fit(&harness, wrap);
        if back_to_start == "scrolling back" {
            wheel(&mut harness, egui::vec2(4000.0, 0.0));
            settle(&mut harness, 240);
        } else {
            let (_, base) = drawn_galley(&harness);
            place_caret(&mut harness, base);
            settle(&mut harness, 10);
        }
        let back: Canvas = canvas(&harness);
        assert_eq!(back.x, 0.0, "{back_to_start}");
        assert!(back.is_pane_width(), "{back_to_start}: {back:?}");
        assert!(!view(&harness).wrapped_canvas_wide);
    }
}

/// Plan check 5: scrolling sideways (and vertically) changes no bytes.
#[test]
fn scrolling_sideways_changes_no_bytes() {
    let _lock = metrics_lock();
    let mut harness = wide_harness(true);
    let text = buffer(&harness).text();
    let revision = buffer(&harness).document_revision();
    let _ = scroll_until_wide(&mut harness);
    for delta in [-300.0, -900.0, 600.0, 4000.0] {
        wheel(&mut harness, egui::vec2(delta, 0.0));
        settle(&mut harness, 30);
    }
    assert_eq!(buffer(&harness).text(), text);
    assert_eq!(buffer(&harness).document_revision(), revision);
}

/// With Markdown off the same text is plain: word wrap on keeps the canvas
/// at the pane's width and the offset at 0, and no Markdown work is done.
/// With word wrap off (Markdown on) the table is a grid and the editor
/// scrolls sideways as it always has, with no wrapped-canvas state.
#[test]
fn markdown_off_and_word_wrap_off_are_unchanged() {
    let _lock = crate::app::capacity_metrics::metrics_test_guard();
    let before = capacity_metrics_snapshot();
    let mut plain = wide_harness(false);
    for _ in 0..200 {
        wheel(&mut plain, DOWN);
        assert!(canvas(&plain).is_pane_width());
    }
    wheel(&mut plain, egui::vec2(-500.0, 0.0));
    settle(&mut plain, 30);
    assert!(canvas(&plain).is_pane_width() && canvas(&plain).x == 0.0);
    assert!(!view(&plain).wrapped_canvas_wide && view(&plain).drawn_grids.is_none());
    let after = capacity_metrics_snapshot();
    assert_eq!(after.markdown_work_since(&before), Vec::new());

    let mut unwrapped = harness_with(&wide_text(), true, |app| {
        app.state.app_settings.editor.word_wrap = false;
    });
    settle(&mut unwrapped, 5);
    for _ in 0..200 {
        wheel(&mut unwrapped, DOWN);
        if table_in_slice(&unwrapped) {
            break;
        }
    }
    wheel(&mut unwrapped, egui::vec2(-500.0, 0.0));
    settle(&mut unwrapped, 30);
    assert!(table_in_slice(&unwrapped));
    assert!(canvas(&unwrapped).x > 100.0);
    assert!(!view(&unwrapped).wrapped_canvas_wide);
    assert_eq!(wrap_width(&unwrapped), f32::INFINITY);
}

/// Two views of one buffer at different pane widths decide for themselves:
/// the table widens only the canvas of the view it is wider than.
#[test]
fn each_view_decides_its_own_canvas() {
    let _lock = metrics_lock();
    let text = super::table_document(TableShape::Rows80Cols4, 32 * 1024);
    let mut tab = tab_with(&text, true);
    let first = tab.layout.active_view_id;
    let _ =
        tab.split_active_view_with_placement(crate::app::domain::SplitAxis::Vertical, false, 0.7);
    tab.activate_view(first);
    let mut harness = wrap_text_only(tab, super::tables::TABLE_LINE, true);
    settle(&mut harness, 5);
    let tab = harness.app().tab_manager.active_tab().expect("tab");
    let decisions: Vec<(bool, f32, f32)> = tab
        .layout
        .views
        .iter()
        .map(|view| {
            let buffer = tab.buffer_for_view(view.id).expect("buffer");
            let canvas = Canvas::of(view, buffer);
            let table = view
                .drawn_grids
                .as_ref()
                .map_or(0.0, |(_, parts)| parts.table_width());
            let pane = view.layout_cache.newest_wrap_width().expect("layout");
            assert_eq!(view.wrapped_canvas_wide, !canvas.is_pane_width());
            assert_eq!(view.wrapped_canvas_wide, table > pane, "{canvas:?} {table}");
            (view.wrapped_canvas_wide, table, pane)
        })
        .collect();
    assert_eq!(decisions.len(), 2);
    assert_ne!(decisions[0].0, decisions[1].0, "{decisions:?}");
}

/// Switching Markdown off while scrolled sideways over a wide table: the
/// next frames show plain text at the pane's width, scrolled back to x = 0,
/// and the view keeps no wide-canvas state; switching it on again starts
/// from x = 0.
#[test]
fn switching_markdown_off_while_scrolled_sideways_resets_the_canvas() {
    let _lock = metrics_lock();
    let mut harness = wide_harness(true);
    let _ = scroll_until_wide(&mut harness);
    wheel(&mut harness, egui::vec2(-500.0, 0.0));
    settle(&mut harness, 240);
    assert!(canvas(&harness).x > 100.0);
    let id = buffer(&harness).id;
    harness.app_mut().set_buffer_markdown(id, false);
    settle(&mut harness, 10);
    let plain = canvas(&harness);
    assert_eq!(plain.x, 0.0, "{plain:?}");
    assert!(plain.is_pane_width(), "{plain:?}");
    assert!(!view(&harness).wrapped_canvas_wide);
    assert!(!table_in_slice(&harness));
    harness.app_mut().set_buffer_markdown(id, true);
    settle(&mut harness, 10);
    assert_eq!(canvas(&harness).x, 0.0);
}
