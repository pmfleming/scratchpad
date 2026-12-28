#![forbid(unsafe_code)]
//! Real editor-path frames: scrolling, typing, selection drag and pane resize
//! over prose, a 64 MiB store-backed file, five views of one buffer and
//! 10,000 tabs, all with Markdown off, then a Markdown document and a 64 MiB
//! store-backed Markdown file with Markdown on and, for the overhead, the
//! same two texts with Markdown off, and a document opening with a grid table
//! at the caps (40×8, 80×4, 100×3) with Markdown on and off, also idle (cache
//! hits) and cold (first display), and keyboard input inside those tables
//! (typing, typing in a column's widest cell, moving between cells, adding
//! a row) and in a pipe block over the caps, and in one cell of a document
//! with 5,000 small tables the locator already holds, idle and typing frames
//! with 1,000 tabs that have Markdown on, and a table at the caps wider
//! than the pane (idle, scrolling through it, sideways scrolling, typing in
//! a cell, first display), and the row and column commands of the context
//! menu on the tables at the caps, and adjacent tables at the caps, two or
//! three in a slice (a caret jump into them, scrolling, resizing, idle),
//! and zooming over prose and tables,
//! and a jump from far down a document to its top, and undo and redo of one
//! character, and what a frame does besides drawing the text: a listed
//! search, a document of one line, and many tabs with repeated names or one
//! just renamed.
//! One Criterion iteration is one frame, timed from input construction to tessellation
//! (`scratchpad::profile::EditorFrameHarness`).
//!
//! Besides Criterion's estimates, every frame's time is kept and summarized
//! as p50/p95/p99 against the 8.33 ms budget. The summary is printed and
//! written as JSON to `$SCRATCHPAD_EDITOR_FRAMES_REPORT`, or by default to
//! `<target>/editor-frames/report.json`. Every Markdown work counter must
//! stay zero across each Markdown-off run; the bench panics otherwise.
//!
//! nix develop -c cargo bench --bench editor_frames
//! nix develop -c cargo bench --bench editor_frames -- editor_frame_typing

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use scratchpad::app::capacity_metrics::{CapacityMetricsSnapshot, capacity_metrics_snapshot};
use scratchpad::profile::{
    EDITOR_FRAME_BUDGET_MS, EDITOR_FRAME_P99_BUDGET_MS, EDITOR_FRAME_WARMUP_FRAMES,
    EditorFrameFixture, EditorFrameHarness, EditorFrameInteraction, EditorFrameWorkload,
    FrameLatencySummary, TableShape, assert_no_markdown_work,
};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

static SCENARIOS: Mutex<Vec<ScenarioReport>> = Mutex::new(Vec::new());

#[derive(Serialize)]
struct ScenarioReport {
    scenario_id: String,
    measurement_contract: serde_json::Value,
    measurement_scope: &'static str,
    budget_ms: f64,
    p99_budget_ms: f64,
    percentile_method: &'static str,
    warmup_frames: usize,
    #[serde(flatten)]
    latency: FrameLatencySummary,
    over_budget: bool,
    layout_cache_hit_count: u64,
    layout_cache_miss_count: u64,
    markdown_work: Vec<(&'static str, u64)>,
}

fn bench_interaction(c: &mut Criterion, interaction: EditorFrameInteraction) {
    let fixtures = EditorFrameFixture::ALL
        .into_iter()
        .chain(EditorFrameFixture::MARKDOWN)
        .chain(EditorFrameFixture::TABLES);
    bench_fixtures(c, interaction, fixtures);
}

fn bench_fixtures(
    c: &mut Criterion,
    interaction: EditorFrameInteraction,
    fixtures: impl Iterator<Item = EditorFrameFixture>,
) {
    let mut group = c.benchmark_group(interaction.group());
    group.sample_size(10);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(4));
    for fixture in fixtures {
        let workload = EditorFrameWorkload::standard(fixture, interaction);
        // Built on first use so a Criterion filter skips unselected fixtures.
        let mut run: Option<(EditorFrameHarness, CapacityMetricsSnapshot)> = None;
        let mut samples = Vec::new();
        group.bench_function(BenchmarkId::from_parameter(fixture.id()), |b| {
            let (harness, _) = run.get_or_insert_with(|| {
                let mut harness = EditorFrameHarness::new(workload);
                harness.warm_up(EDITOR_FRAME_WARMUP_FRAMES);
                (harness, capacity_metrics_snapshot())
            });
            b.iter_custom(|frames| {
                let mut measured = Duration::ZERO;
                for _ in 0..frames {
                    let sample = std::hint::black_box(harness.run_frame());
                    samples.push(sample.elapsed_ns);
                    measured += Duration::from_nanos(sample.elapsed_ns as u64);
                }
                measured
            });
        });
        if let Some((harness, before)) = run {
            let after = capacity_metrics_snapshot();
            drop(harness);
            record_scenario(&workload, &samples, &before, &after);
        }
    }
    group.finish();
}

fn record_scenario(
    workload: &EditorFrameWorkload,
    samples: &[u128],
    before: &CapacityMetricsSnapshot,
    after: &CapacityMetricsSnapshot,
) {
    let scenario_id = workload.scenario_id();
    if !workload.fixture.markdown() {
        assert_no_markdown_work(before, after, &scenario_id);
    }
    let latency = FrameLatencySummary::from_samples(samples);
    println!(
        "{scenario_id:<44} frames={:>6} p50={:>7.3} ms p95={:>7.3} ms p99={:>7.3} ms max={:>8.3} ms budget={EDITOR_FRAME_BUDGET_MS} ms{}",
        latency.frame_count,
        latency.p50_ms,
        latency.p95_ms,
        latency.p99_ms,
        latency.max_ms,
        if latency.over_budget() {
            " OVER BUDGET"
        } else {
            ""
        }
    );
    let report = ScenarioReport {
        scenario_id,
        measurement_contract: workload.measurement_contract(),
        measurement_scope: "end_to_end_event_to_tessellation",
        budget_ms: EDITOR_FRAME_BUDGET_MS,
        p99_budget_ms: EDITOR_FRAME_P99_BUDGET_MS,
        percentile_method: "empirical_nearest_rank",
        warmup_frames: EDITOR_FRAME_WARMUP_FRAMES,
        latency,
        over_budget: latency.over_budget(),
        layout_cache_hit_count: after
            .layout_cache_hit_count
            .saturating_sub(before.layout_cache_hit_count),
        layout_cache_miss_count: after
            .layout_cache_miss_count
            .saturating_sub(before.layout_cache_miss_count),
        markdown_work: after.markdown_work_since(before),
    };
    SCENARIOS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(report);
}

fn write_report(_: &mut Criterion) {
    let scenarios = std::mem::take(
        &mut *SCENARIOS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    if scenarios.is_empty() {
        return;
    }
    let path = std::env::var_os("SCRATCHPAD_EDITOR_FRAMES_REPORT")
        .map(PathBuf::from)
        .unwrap_or_else(default_report_path);
    let report = serde_json::json!({
        "meta": {
            "generated_from": "benches/editor_frames.rs",
            "renderer_scope": "egui event/update/layout/paint/tessellation; no GPU or present",
            "frame_samples": "every frame Criterion ran, after the harness warm-up",
            "fixture_kind": scratchpad::profile::fixtures::kind(),
            "fixture_revision": scratchpad::profile::fixtures::REVISION,
        },
        "scenarios": scenarios,
    });
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create editor frame report directory");
    }
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(&report).expect("serialize editor frame report"),
    )
    .expect("write editor frame report");
    println!("editor frame report: {}", path.display());
}

fn default_report_path() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"))
        .join("editor-frames")
        .join("report.json")
}

fn bench_scroll(c: &mut Criterion) {
    bench_interaction(c, EditorFrameInteraction::Scroll);
}

fn bench_typing(c: &mut Criterion) {
    bench_interaction(c, EditorFrameInteraction::Typing);
}

fn bench_selection_drag(c: &mut Criterion) {
    bench_interaction(c, EditorFrameInteraction::SelectionDrag);
}

fn bench_resize(c: &mut Criterion) {
    bench_interaction(c, EditorFrameInteraction::Resize);
}

/// Zooming over prose, over tables (one that fits the pane, one that wraps, a
/// wider one that does not, a large one) and over adjacent tables.
fn bench_zoom(c: &mut Criterion) {
    use EditorFrameFixture as Fixture;
    let tables = [
        TableShape::Rows40Cols8,
        TableShape::Wrapped40Cols6,
        TableShape::Wide40Cols8,
        TableShape::Rows50000Cols4,
    ];
    let fixtures = [Fixture::Prose, Fixture::MarkdownProse]
        .into_iter()
        .chain(tables.map(Fixture::MarkdownTable))
        .chain([Fixture::AdjacentTables]);
    bench_fixtures(c, EditorFrameInteraction::Zoom, fixtures);
}

/// Cache-hit frames over the grid-table fixtures.
fn bench_idle(c: &mut Criterion) {
    bench_fixtures(
        c,
        EditorFrameInteraction::Idle,
        EditorFrameFixture::TABLES.into_iter(),
    );
}

/// First display of the grid-table fixtures.
fn bench_cold(c: &mut Criterion) {
    bench_fixtures(
        c,
        EditorFrameInteraction::Cold,
        EditorFrameFixture::TABLES.into_iter(),
    );
}

/// Keyboard input inside the grid tables: typing in a narrow cell (on and
/// off, and in a pipe block over the caps), typing in a column's widest
/// cell, moving between cells, and adding a row.
fn bench_table_input(c: &mut Criterion) {
    let markdown_on = EditorFrameFixture::TABLES
        .into_iter()
        .filter(|fixture| fixture.markdown());
    bench_fixtures(
        c,
        EditorFrameInteraction::TableTyping,
        EditorFrameFixture::TABLES
            .into_iter()
            .chain(EditorFrameFixture::TABLE_OVER_CAP),
    );
    for interaction in [
        EditorFrameInteraction::TableTypingWidest,
        EditorFrameInteraction::TableNavigation,
        EditorFrameInteraction::TableAddRow,
    ] {
        bench_fixtures(c, interaction, markdown_on.clone());
    }
    // Typing in one cell with thousands of tables already found.
    bench_fixtures(
        c,
        EditorFrameInteraction::TableTyping,
        std::iter::once(EditorFrameFixture::ManyTables),
    );
}

/// A table at the caps wider than the pane and not wrapped (it widens the
/// canvas), Markdown on and off: idle (cache hits), wheel scrolling through
/// it, sideways wheel scrolling, typing in a cell, and first display.
fn bench_wide_table(c: &mut Criterion) {
    for interaction in [
        EditorFrameInteraction::Idle,
        EditorFrameInteraction::Scroll,
        EditorFrameInteraction::SidewaysScroll,
        EditorFrameInteraction::TableTyping,
        EditorFrameInteraction::Cold,
    ] {
        bench_fixtures(c, interaction, EditorFrameFixture::WIDE_TABLE.into_iter());
    }
}

/// A table word wrap wraps to the pane, Markdown on and off: as the wide one,
/// and resizing the pane, which lays it out again.
fn bench_wrapped_table(c: &mut Criterion) {
    for interaction in [
        EditorFrameInteraction::Idle,
        EditorFrameInteraction::Scroll,
        EditorFrameInteraction::Resize,
        EditorFrameInteraction::TableTyping,
        EditorFrameInteraction::Cold,
    ] {
        bench_fixtures(
            c,
            interaction,
            EditorFrameFixture::WRAPPED_TABLE.into_iter(),
        );
    }
}

/// Tables of thousands of rows or dozens of columns: idle (cache hits),
/// wheel scrolling through them, typing beside them, in a cell and in a
/// column's widest cell, first display, and inserting a row and a column.
fn bench_large_tables(c: &mut Criterion) {
    let fixtures = EditorFrameFixture::LARGE_TABLES.into_iter();
    let markdown_on = fixtures.clone().filter(|fixture| fixture.markdown());
    for interaction in [
        EditorFrameInteraction::Idle,
        EditorFrameInteraction::Scroll,
        EditorFrameInteraction::Typing,
        EditorFrameInteraction::TableTyping,
        EditorFrameInteraction::Cold,
    ] {
        bench_fixtures(c, interaction, fixtures.clone());
    }
    bench_fixtures(
        c,
        EditorFrameInteraction::TableTypingWidest,
        markdown_on.clone(),
    );
    for interaction in EditorFrameInteraction::LARGE_TABLE_COMMANDS {
        bench_fixtures(c, interaction, markdown_on.clone());
    }
}

/// Row and column commands on the grid tables at the caps, as the context
/// menu applies them: the frame that applies each command and the frame
/// that lays the edited table out (insertions end at the cap shape,
/// deletions start at it).
fn bench_table_commands(c: &mut Criterion) {
    let markdown_on = EditorFrameFixture::TABLES
        .into_iter()
        .filter(|fixture| fixture.markdown());
    for interaction in EditorFrameInteraction::TABLE_COMMANDS {
        bench_fixtures(c, interaction, markdown_on.clone());
    }
}

/// Idle frames and typing with 1,000 tabs that have Markdown on, one
/// active: the fence indexes of the other documents cost nothing per frame.
fn bench_idle_markdown_tabs(c: &mut Criterion) {
    for interaction in [EditorFrameInteraction::Idle, EditorFrameInteraction::Typing] {
        bench_fixtures(
            c,
            interaction,
            std::iter::once(EditorFrameFixture::IdleMarkdownTabs),
        );
    }
}

/// Adjacent grid tables at the caps, two or three in one slice: a caret
/// jump into tables nothing has laid out (and the frames after it), wheel
/// scrolling through them, resizing over them, and idle frames.
fn bench_adjacent_tables(c: &mut Criterion) {
    for interaction in [
        EditorFrameInteraction::TableJump,
        EditorFrameInteraction::Scroll,
        EditorFrameInteraction::Resize,
        EditorFrameInteraction::Idle,
    ] {
        bench_fixtures(
            c,
            interaction,
            std::iter::once(EditorFrameFixture::AdjacentTables),
        );
    }
}

/// Ctrl+Home from far down a document, and undo and redo of one character,
/// in an in-memory file and a 64 MiB file on disk.
fn bench_long_reach(c: &mut Criterion) {
    for interaction in [
        EditorFrameInteraction::JumpUp,
        EditorFrameInteraction::UndoRedo,
    ] {
        bench_fixtures(
            c,
            interaction,
            [EditorFrameFixture::Prose, EditorFrameFixture::StoreLarge].into_iter(),
        );
    }
}

/// What a frame does besides drawing the text: idle frames beside a listed
/// search, idle and typing frames over a document of one line, and idle
/// frames over many tabs with unique and with repeated names, the last also
/// right after a rename.
fn bench_frame_upkeep(c: &mut Criterion) {
    use EditorFrameFixture as Fixture;
    let results = [Fixture::SearchResults, Fixture::SearchResultsFragmented];
    let one_line = [Fixture::OneLine, Fixture::OneLineStore];
    let names = [Fixture::ManyTabs, Fixture::RepeatedNames];
    let idle = results.into_iter().chain(one_line).chain(names);
    bench_fixtures(c, EditorFrameInteraction::Idle, idle);
    // Not the 64 MiB line: once Enter has split it, the editor lays out all of
    // it, which takes seconds a frame.
    let short_line = std::iter::once(Fixture::OneLine);
    bench_fixtures(c, EditorFrameInteraction::Typing, short_line);
    bench_fixtures(c, EditorFrameInteraction::Renamed, names.into_iter());
}

criterion_group!(
    benches,
    bench_scroll,
    bench_typing,
    bench_selection_drag,
    bench_resize,
    bench_zoom,
    bench_idle,
    bench_cold,
    bench_table_input,
    bench_wide_table,
    bench_wrapped_table,
    bench_large_tables,
    bench_table_commands,
    bench_idle_markdown_tabs,
    bench_adjacent_tables,
    bench_long_reach,
    bench_frame_upkeep,
    write_report
);
criterion_main!(benches);
