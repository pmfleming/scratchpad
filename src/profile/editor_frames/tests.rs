//! Each interaction must reach the real editor and do the work its bench
//! claims to measure. Sizes are scaled down; the code paths are the same.
use super::{
    EditorFrameFixture, EditorFrameHarness, EditorFrameInteraction, EditorFrameWorkload,
    FrameLatencySummary, TYPING_SCRIPT,
};
use crate::ScratchpadApp;
use crate::app::domain::EditorViewState;
use crate::app::ui::scrolling::DisplayRow;
use eframe::egui;

fn small(fixture: EditorFrameFixture, interaction: EditorFrameInteraction) -> EditorFrameHarness {
    let mut workload = EditorFrameWorkload::standard(fixture, interaction);
    workload.document_bytes = workload.document_bytes.min(1024 * 1024);
    workload.tab_count = workload.tab_count.min(40);
    EditorFrameHarness::new(workload)
}

fn active_view(app: &ScratchpadApp) -> &EditorViewState {
    app.tab_manager
        .active_tab()
        .and_then(|tab| tab.layout.active_view())
        .expect("active view")
}

/// The active tab's active buffer.
fn active_buffer(app: &ScratchpadApp) -> &crate::app::domain::BufferState {
    app.tab_manager.active_tab().expect("tab").active_buffer()
}

/// The shape, rows and columns of a grid-table fixture, checked to be
/// within the table caps; `None` for any other fixture.
fn table_within_caps(fixture: EditorFrameFixture) -> Option<(super::TableShape, usize, usize)> {
    let (EditorFrameFixture::MarkdownTable(shape) | EditorFrameFixture::MarkdownTableOff(shape)) =
        fixture
    else {
        return None;
    };
    let (rows, columns, _) = shape.dimensions();
    let cells = rows * columns;
    assert!(shape.table().len() <= 8 * 1024, "{fixture:?}: bytes");
    assert!(
        cells <= crate::app::domain::markdown::MAX_TABLE_CELLS,
        "{fixture:?}: cells"
    );
    Some((shape, rows, columns))
}

/// The first visible character of every view in the active tab. The wheel
/// scrolls whichever view is under the pointer, not necessarily the focused one.
fn first_row_starts(app: &ScratchpadApp) -> Vec<Option<u32>> {
    let tab = app.tab_manager.active_tab().expect("tab");
    tab.layout
        .views
        .iter()
        .map(|view| {
            view.latest_display_snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.row_char_range(DisplayRow(0)))
                .map(|range| range.start)
        })
        .collect()
}

#[test]
fn typing_edits_the_focused_buffer_every_frame_and_the_script_is_net_zero() {
    for fixture in EditorFrameFixture::ALL {
        let mut harness = small(fixture, EditorFrameInteraction::Typing);
        let buffer = |harness: &EditorFrameHarness| {
            let tab = harness.app().tab_manager.active_tab().expect("tab");
            let view = tab.layout.active_view().expect("view");
            let buffer = tab.buffer_for_view(view.id).expect("buffer");
            (buffer.document_revision(), buffer.text())
        };
        let (mut revision, original) = buffer(&harness);
        for _ in 0..TYPING_SCRIPT.len() {
            let _ = harness.run_frame();
            let (next, _) = buffer(&harness);
            assert_ne!(next, revision, "{fixture:?}: every typing frame edits");
            revision = next;
        }
        assert_eq!(buffer(&harness).1, original, "{fixture:?}");
    }
}

#[test]
fn selection_drag_extends_a_selection_inside_the_editor() {
    for fixture in EditorFrameFixture::ALL {
        let mut harness = small(fixture, EditorFrameInteraction::SelectionDrag);
        let mut selections = Vec::new();
        for _ in 0..super::DRAG_FRAMES - 1 {
            let _ = harness.run_frame();
            let cursor = active_view(harness.app()).cursor_range.expect("cursor");
            selections.push(cursor.as_sorted_char_range());
        }
        let last = selections.last().cloned().expect("selection");
        assert!(!last.is_empty(), "{fixture:?}: drag selects text");
        selections.dedup();
        assert!(
            selections.len() > super::DRAG_FRAMES / 2,
            "{fixture:?}: the selection changes on most frames: {selections:?}"
        );
    }
}

#[test]
fn resize_rewraps_and_scroll_moves_the_visible_slice() {
    let mut harness = small(EditorFrameFixture::Prose, EditorFrameInteraction::Resize);
    let rows = |harness: &EditorFrameHarness| {
        active_view(harness.app())
            .latest_display_snapshot
            .as_ref()
            .map(|snapshot| snapshot.row_char_range(DisplayRow(1)))
    };
    let _ = harness.run_frame();
    let wide = rows(&harness);
    for _ in 1..super::RESIZE_STEPS {
        let _ = harness.run_frame();
    }
    assert_ne!(rows(&harness), wide, "narrowing changes where rows wrap");

    for fixture in EditorFrameFixture::ALL {
        let mut harness = small(fixture, EditorFrameInteraction::Scroll);
        let _ = harness.run_frame();
        let tops = first_row_starts(harness.app());
        for _ in 0..20 {
            let _ = harness.run_frame();
        }
        assert_ne!(first_row_starts(harness.app()), tops, "{fixture:?}");
    }
}

#[test]
fn latency_summary_uses_nearest_rank_percentiles() {
    let samples: Vec<u128> = (1..=100).map(|ms| ms * 1_000_000).collect();
    let summary = FrameLatencySummary::from_samples(&samples);
    assert_eq!(summary.frame_count, 100);
    assert_eq!(summary.p50_ms, 50.0);
    assert_eq!(summary.p95_ms, 95.0);
    assert_eq!(summary.p99_ms, 99.0);
    assert_eq!(summary.max_ms, 100.0);
    assert_eq!(summary.mean_ms, 50.5);
    assert!(summary.over_budget());
    assert_eq!(FrameLatencySummary::from_samples(&[]).frame_count, 0);
}

/// The Markdown fixtures measure what they claim: the index is built before
/// measurement, headings are drawn in the heading colour, and every
/// interaction keeps the index complete and in step with the text.
#[test]
fn markdown_fixtures_colour_headings_and_keep_the_index_current() {
    let _guard = crate::app::capacity_metrics::markdown_work_guard();
    let markdown_on = EditorFrameFixture::MARKDOWN
        .into_iter()
        .filter(|f| f.markdown());
    for fixture in markdown_on {
        for interaction in EditorFrameInteraction::ALL {
            let mut harness = small(fixture, interaction);
            harness.warm_up(TYPING_SCRIPT.len() * 2);
            let app = harness.app();
            let buffer = active_buffer(app);
            assert!(buffer.markdown);
            let index = app.markdown_fence_index(buffer.id).expect("index");
            assert_eq!(
                index.status(),
                crate::app::domain::markdown::FenceIndexStatus::Complete,
                "{fixture:?} {interaction:?}"
            );
            let tree = buffer.document().piece_tree();
            assert_eq!(
                index.frontier(),
                tree.line_index_at_offset(tree.len_chars()) + 1
            );
            let galley = active_view(app).layout_cache.newest().expect("galley");
            let heading = app.state.app_settings.editor_heading_color();
            assert!(
                galley
                    .job
                    .sections
                    .iter()
                    .any(|s| s.format.color == heading),
                "{fixture:?} {interaction:?}: headings are coloured"
            );
        }
    }
}

/// The grid-table fixtures measure what they claim: the table is within the
/// caps and drawn as a grid in every interaction (with Markdown off, never),
/// typing edits the line below the table, and cold frames miss every cache.
#[test]
fn table_fixtures_draw_a_grid_at_the_caps() {
    use crate::app::capacity_metrics::capacity_metrics_snapshot;
    let _guard = crate::app::capacity_metrics::metrics_test_guard();
    for fixture in EditorFrameFixture::TABLES {
        let (shape, rows, _) = table_within_caps(fixture).expect("a table fixture");
        for interaction in [
            EditorFrameInteraction::Idle,
            EditorFrameInteraction::Scroll,
            EditorFrameInteraction::Typing,
            EditorFrameInteraction::Resize,
            EditorFrameInteraction::Cold,
        ] {
            let context = format!("{fixture:?} {interaction:?}");
            let mut harness = small(fixture, interaction);
            let before = capacity_metrics_snapshot();
            harness.warm_up(TYPING_SCRIPT.len());
            let after = capacity_metrics_snapshot();
            let view = active_view(harness.app());
            let parts = view.layout_cache.newest_parts();
            if !fixture.markdown() || interaction == EditorFrameInteraction::Scroll {
                // The wheel may have scrolled the table out of the slice.
                assert!(fixture.markdown() || parts.is_none(), "{context}");
                continue;
            }
            let parts = parts.unwrap_or_else(|| panic!("{context}: a grid"));
            assert_eq!(parts.tables[0].table_rows, rows, "{context}");
            let misses = after.layout_cache_miss_count - before.layout_cache_miss_count;
            let measured = after.markdown_cell_width_measurement_count
                - before.markdown_cell_width_measurement_count;
            if interaction == EditorFrameInteraction::Cold {
                let frames = TYPING_SCRIPT.len() as u64;
                assert!(misses >= frames, "{context}: every frame misses");
                assert!(measured > 0, "{context}: cells are measured");
            }
            if interaction == EditorFrameInteraction::Typing {
                let cursor = view.cursor_range.expect("caret").primary.index;
                let tree = active_buffer(harness.app()).document().piece_tree();
                let line = tree.line_index_at_offset(cursor);
                assert_eq!(line, shape.line_below(), "{context}: next to the table");
            }
        }
    }
}

/// The table input benches measure what they claim: typing in the short cell
/// edits the table without moving a column, typing in the widest cell moves
/// columns, navigation edits nothing, adding a row grows the table to its
/// cap and undo shrinks it again, and the pipe block over the caps stays
/// plain source.
#[test]
fn table_input_fixtures_edit_inside_the_table() {
    use super::TableShape;
    let _guard = crate::app::capacity_metrics::markdown_work_guard();
    let shape = TableShape::Rows40Cols8;
    let fixture = EditorFrameFixture::MarkdownTable(shape);
    let state = |harness: &EditorFrameHarness| {
        let view = active_view(harness.app());
        let parts = view.layout_cache.newest_parts().cloned();
        (
            active_buffer(harness.app()).document_revision(),
            parts.map(|parts| (parts.tables[0].pipe_x.clone(), parts.tables[0].table_rows)),
        )
    };
    for (interaction, edits, columns_move) in [
        (EditorFrameInteraction::TableTyping, true, false),
        (EditorFrameInteraction::TableTypingWidest, true, true),
        (EditorFrameInteraction::TableNavigation, false, false),
    ] {
        let mut harness = small(fixture, interaction);
        let (mut revision, first) = state(&harness);
        let first = first.expect("a grid");
        let mut moved = false;
        for frame in 0..10 {
            let _ = harness.run_frame();
            let (next, grid) = state(&harness);
            let grid = grid.unwrap_or_else(|| panic!("{interaction:?} {frame}: a grid"));
            assert_eq!(next != revision, edits, "{interaction:?} frame {frame}");
            moved |= grid.0 != first.0;
            revision = next;
        }
        assert_eq!(moved, columns_move, "{interaction:?}: columns moved");
    }
    let (rows, _, _) = shape.dimensions();
    let mut harness = small(fixture, EditorFrameInteraction::TableAddRow);
    let mut seen = Vec::new();
    for _ in 0..4 {
        let _ = harness.run_frame();
        seen.push(state(&harness).1.expect("a grid").1);
    }
    assert!(
        seen.contains(&rows) && seen.contains(&(rows - 1)),
        "{seen:?}"
    );
    assert!(seen.windows(2).all(|pair| pair[0] != pair[1]), "{seen:?}");
    for fixture in EditorFrameFixture::TABLE_OVER_CAP {
        let mut harness = small(fixture, EditorFrameInteraction::TableTyping);
        let (mut revision, _) = state(&harness);
        for _ in 0..4 {
            let _ = harness.run_frame();
            let (next, grid) = state(&harness);
            assert!(grid.is_none(), "{fixture:?}: plain source");
            assert_ne!(next, revision, "{fixture:?}: typing edits");
            revision = next;
        }
    }
}

/// The wide-table fixture measures what it claims: with Markdown on the
/// table (at the caps) is a grid wider than the pane, the canvas widens,
/// and the sideways wheel scrolls; with Markdown off the canvas stays at
/// the pane's width.
#[test]
fn the_wide_table_fixture_widens_the_canvas_and_scrolls_sideways() {
    use super::canvas_support::Canvas;
    let _guard = crate::app::capacity_metrics::markdown_work_guard();
    for fixture in EditorFrameFixture::WIDE_TABLE {
        assert!(table_within_caps(fixture).is_some(), "{fixture:?}: a table");
        for interaction in [
            EditorFrameInteraction::Idle,
            EditorFrameInteraction::Scroll,
            EditorFrameInteraction::SidewaysScroll,
            EditorFrameInteraction::TableTyping,
            EditorFrameInteraction::Cold,
        ] {
            let mut harness = small(fixture, interaction);
            let mut offsets = Vec::new();
            for _ in 0..40 {
                let _ = harness.run_frame();
                offsets.push(active_view(harness.app()).scroll.horizontal_px());
            }
            let view = active_view(harness.app());
            let tab = harness.app().tab_manager.active_tab().expect("tab");
            let canvas = Canvas::of(view, tab.buffer_for_view(view.id).expect("buffer"));
            let context = format!("{fixture:?} {interaction:?}: {canvas:?}");
            if !fixture.markdown() {
                assert!(canvas.is_pane_width() && canvas.x == 0.0, "{context}");
                continue;
            }
            if interaction == EditorFrameInteraction::Scroll {
                continue; // the wheel may have scrolled the table out of the slice
            }
            assert!(view.drawn_grids.is_some(), "{context}: a grid");
            assert!(!canvas.is_pane_width(), "{context}: wider than the pane");
            if interaction == EditorFrameInteraction::SidewaysScroll {
                offsets.dedup();
                assert!(offsets.len() > 30, "{context}: the view moves: {offsets:?}");
            }
        }
    }
}

/// The rows and columns of the table in `app`'s text (from the third line to
/// the first empty one), checking that every row has the same cells.
fn table_shape_in_text(app: &ScratchpadApp) -> (usize, usize) {
    use crate::app::domain::markdown::GridRow;
    let text = active_buffer(app).document().piece_tree().extract_text();
    let lines = text.lines().skip(2).take_while(|line| !line.is_empty());
    let rows: Vec<_> = lines
        .map(|line| GridRow::parse(line).expect("a row"))
        .collect();
    let columns = rows.first().map_or(0, |row| row.cells().len());
    assert!(rows.iter().all(|row| row.cells().len() == columns));
    (rows.len(), columns)
}

/// Each row and column command scenario applies its command on every
/// measured frame at every cap shape (the layout frame is measured at one
/// shape): insertions end at the shape and deletions start at it, the table
/// is a grid after each frame, and every frame edits the document.
#[test]
fn table_command_fixtures_apply_each_command_at_the_caps() {
    use super::{CommandFrame, TableShape};
    use crate::app::domain::markdown::TableCommand;
    let _guard = crate::app::capacity_metrics::markdown_work_guard();
    let scenarios = TableShape::ALL.into_iter().flat_map(|shape| {
        let interactions = EditorFrameInteraction::TABLE_COMMANDS.into_iter();
        interactions.map(move |interaction| (shape, interaction))
    });
    for (shape, interaction) in scenarios {
        let EditorFrameInteraction::TableCommand(command, measured) = interaction else {
            panic!("{interaction:?} is not a table command");
        };
        let layout = measured == CommandFrame::Layout;
        if layout && shape != TableShape::Rows40Cols8 {
            continue;
        }
        let (rows, columns, _) = shape.dimensions();
        let expected = match command {
            TableCommand::DeleteRow => (rows - 1, columns),
            TableCommand::DeleteColumn => (rows, columns - 1),
            _ => (rows, columns),
        };
        let mut harness = small(EditorFrameFixture::MarkdownTable(shape), interaction);
        for frame in 0..3 {
            let context = format!("{shape:?} {command:?} {measured:?} frame {frame}");
            let revision = active_buffer(harness.app()).document_revision();
            let _ = harness.run_frame();
            let app = harness.app();
            let edited = active_buffer(app).document_revision() != revision;
            assert!(edited, "{context}: the frame edits");
            assert_eq!(table_shape_in_text(app), expected, "{context}");
            let parts = active_view(app).layout_cache.newest_parts();
            let drawn = parts.map(|parts| (parts.tables[0].table_rows, parts.tables[0].columns));
            assert!(
                !layout || drawn == Some(expected),
                "{context}: laid out {drawn:?}"
            );
        }
    }
}

/// The 64 MiB Markdown fixture's index fits the fence-index memory budget,
/// so its benches start from a complete index (the harness requires it):
/// entries per block of the fixture's text, times its blocks, times the
/// bytes an entry is charged.
#[test]
fn the_64_mib_markdown_fixture_index_fits_the_memory_budget() {
    let _guard = crate::app::capacity_metrics::markdown_work_guard();
    let blocks = 64;
    let document = crate::app::domain::TextDocument::new(super::MARKDOWN_BLOCK.repeat(blocks));
    let mut index = crate::app::domain::markdown::FenceIndex::new();
    let mut job = index.begin_scan(1, document.snapshot());
    loop {
        let step = job.step(1 << 20);
        if let Some(batch) = step.batch {
            index.apply_batch(batch);
        }
        if step.finished {
            break;
        }
    }
    assert_eq!(index.entry_count() % blocks, 0);
    let per_block = index.entry_count() / blocks;
    let entry_bytes = index.charged_bytes() / index.entry_capacity();
    let fixture_blocks = super::STORE_BYTES.div_ceil(super::MARKDOWN_BLOCK.len());
    let needed = fixture_blocks * per_block * entry_bytes;
    let budget = crate::app::memory_budget::MARKDOWN_FENCE_INDEX_BUDGET_BYTES as usize;
    assert!(
        needed <= budget * 3 / 4,
        "{per_block} entries per block of {entry_bytes} B: {needed} B of {budget} B"
    );
}

#[test]
fn a_jump_up_lands_on_the_first_line_from_far_below() {
    for fixture in [EditorFrameFixture::Prose, EditorFrameFixture::StoreLarge] {
        let mut harness = small(fixture, EditorFrameInteraction::JumpUp);
        for _ in 0..2 {
            let before = active_buffer(harness.app()).line_count();
            assert!(before > 1_000, "{fixture:?}: {before} lines");
            for _ in 0..super::jump_up::JUMP_CYCLE {
                let _ = harness.run_frame();
            }
            let cursor = active_view(harness.app()).cursor_range.expect("cursor");
            assert_eq!(cursor.as_sorted_char_range(), 0..0, "{fixture:?}");
            assert_eq!(first_row_starts(harness.app()), [Some(0)], "{fixture:?}");
        }
    }
}

#[test]
fn undo_and_redo_frames_replay_one_character_of_the_open_file() {
    let mut harness = small(
        EditorFrameFixture::StoreLarge,
        EditorFrameInteraction::UndoRedo,
    );
    let state = |harness: &EditorFrameHarness| {
        let buffer = active_buffer(harness.app());
        let compared = buffer.saved_text_to_compare().is_none();
        let len = buffer.document().piece_tree().len_chars();
        (len, buffer.is_dirty && compared)
    };
    let (edited, dirty) = state(&harness);
    assert!(dirty, "the typed character differs from the file");
    for _ in 0..2 {
        let _ = harness.run_frame();
        assert_eq!(state(&harness), (edited - 1, false), "may be the file");
        let _ = harness.run_frame();
        assert_eq!(state(&harness), (edited, true), "typed again");
    }
}

/// Vertices drawn by one frame with `event`: a pane without its text draws
/// about a tenth of a full one.
fn drawn_vertices(harness: &mut EditorFrameHarness, event: Option<egui::Event>) -> usize {
    let sample = harness.frames.run_event_to_tessellation_frame(|frames| {
        let mut input = frames.timed_input(super::PROFILE_SCREEN_SIZE);
        input.events.extend(event);
        input
    });
    sample.vertex_count
}

#[test]
fn the_frame_a_far_caret_jump_arrives_in_draws_the_text_it_lands_on() {
    let _guard = crate::app::capacity_metrics::markdown_work_guard();
    use super::jump_up::ctrl_key;
    for fixture in [
        EditorFrameFixture::Prose,
        EditorFrameFixture::StoreLarge,
        EditorFrameFixture::MarkdownProse,
        EditorFrameFixture::SharedViews,
    ] {
        let mut harness = small(fixture, EditorFrameInteraction::Idle);
        let full = drawn_vertices(&mut harness, None);
        for key in [egui::Key::End, egui::Key::Home] {
            let drawn = drawn_vertices(&mut harness, Some(ctrl_key(key)));
            assert!(
                drawn * 10 > full * 7,
                "{fixture:?} {key:?}: {drawn} of {full}"
            );
            let passes = harness.frames.ctx().cumulative_pass_nr();
            for _ in 0..3 {
                let _ = drawn_vertices(&mut harness, None);
            }
            assert_eq!(
                harness.frames.ctx().cumulative_pass_nr(),
                passes + 3,
                "{fixture:?} {key:?}: later frames are drawn once"
            );
        }
        // A jump the app makes, as a search result or Go to Line does.
        for line in [900, 0] {
            super::table_input::set_caret(harness.app_mut(), line, 0);
            let drawn = drawn_vertices(&mut harness, None);
            assert!(
                drawn * 10 > full * 7,
                "{fixture:?} line {line}: {drawn} of {full}"
            );
        }
    }
}

#[test]
fn the_upkeep_fixtures_show_what_they_measure() {
    let results = small(
        EditorFrameFixture::SearchResultsFragmented,
        EditorFrameInteraction::Idle,
    );
    assert!(results.app().search_match_count() > 10);
    assert!(results.app().state.search_state.panel.open);

    let mut one_line = small(EditorFrameFixture::OneLine, EditorFrameInteraction::Typing);
    one_line.warm_up(1);
    let buffer = active_buffer(one_line.app());
    assert_eq!(buffer.line_count(), 1);
    assert!(!buffer.has_visible_control_substitutions().unwrap());

    let mut renamed = small(
        EditorFrameFixture::RepeatedNames,
        EditorFrameInteraction::Renamed,
    );
    let shared = |harness: &EditorFrameHarness| {
        let tabs = harness.app().tab_manager.tabs.as_slice();
        tabs.iter()
            .filter(|tab| tab.active_buffer().name == tabs[1].active_buffer().name)
            .count()
    };
    renamed.warm_up(1);
    assert_eq!(shared(&renamed), 10, "renamed to its own name");
    renamed.warm_up(1);
    assert_eq!(shared(&renamed), 9, "renamed to the name of the next ten");
}
