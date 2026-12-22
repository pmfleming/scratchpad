//! Production-path measurement boundaries. Headless rendering ends at tessellation, never present.
use crate::{
    ScratchpadApp,
    app::{
        app_state::SearchScope,
        capacity_metrics::CapacityMetricsSnapshot,
        domain::{BufferState, WorkspaceTab},
        services::{
            chunk_store::{Chunk, ChunkStoreHandle},
            session_store::SessionStore,
        },
    },
};
use eframe::{App, egui};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

pub(super) fn render_app(app: &mut ScratchpadApp, ctx: &egui::Context) -> usize {
    let mut frame = eframe::Frame::_new_kittest();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 720.0),
        )),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        App::logic(app, ui.ctx(), &mut frame);
        egui::CentralPanel::default().show(ui, |ui| App::ui(app, ui, &mut frame));
    });
    let primitives = ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
    output.textures_delta.clear();
    assert!(
        !primitives.is_empty(),
        "first-render probe produced no render primitives"
    );
    primitives.len()
}

pub fn run_file_first_render_preparation(path: &std::path::Path) -> (u128, usize) {
    super::support::with_isolated_app("file-first-render", |app| {
        let ctx = egui::Context::default();
        crate::app::app_state::prepare_context_before_first_frame(app, &ctx);
        let start = Instant::now();
        crate::app::services::file_controller::FileController::open_paths_async(
            app,
            vec![path.to_path_buf()],
        );
        let primitives = render_opened_file(app, &ctx, path);
        (start.elapsed().as_nanos(), primitives)
    })
}

// Small files arrive asynchronously; a tessellated untitled/loading frame is
// not the first visible file. Poll the production I/O handler until the requested
// document is active, then include its render preparation in the measured interval.
// Staged large files may legitimately render their preview before full hydration.
pub(super) fn render_opened_file(
    app: &mut ScratchpadApp,
    ctx: &egui::Context,
    path: &std::path::Path,
) -> usize {
    let expected = path
        .canonicalize()
        .expect("requested first-visible file exists");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        app.poll_background_io(ctx);
        if !app
            .tab_manager
            .cold_session_tabs()
            .contains_key(&app.tab_manager.active_tab_index)
            && app.tab_manager.active_tab().is_some_and(|tab| {
                tab.active_buffer()
                    .path
                    .as_deref()
                    .is_some_and(|opened| crate::app::paths_match(opened, &expected))
            })
        {
            return render_app(app, ctx);
        }
        assert!(
            Instant::now() < deadline,
            "requested file never became visible: {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

pub fn search_workflow_sample(mode: &str, targets: usize, bytes_per_target: usize) -> Value {
    let setup = Instant::now();
    super::support::with_isolated_app("search-workflow", |app| {
        install_search_targets(app, mode, targets, bytes_per_target);
        let expected = if mode == "active" { 1 } else { targets };
        let mut sample = measure_installed_search(app, setup, expected);
        sample["actual_total_bytes"] = json!(targets * bytes_per_target);
        sample
    })
}

/// Renders the installed workspace, searches it for `needle` and reports the
/// timings; `setup` is when installing it began.
pub(super) fn measure_installed_search(
    app: &mut ScratchpadApp,
    setup: Instant,
    expected: usize,
) -> Value {
    let ctx = egui::Context::default();
    crate::app::app_state::prepare_context_before_first_frame(app, &ctx);
    render_app(app, &ctx);
    let baseline = LayoutBaseline::take(app);
    let setup_elapsed_ns = setup.elapsed().as_nanos();
    let timings = measure_search(app, &ctx, &baseline);
    assert_eq!(
        app.search_match_count(),
        expected,
        "search correctness must hold before judging latency"
    );
    json!({"setup_elapsed_ns":setup_elapsed_ns,"dispatch":timings.dispatch_ns,
        "first_result":timings.first_result_ns,"first_render":timings.first_render_ns,"completion":timings.completion_ns,
        "match_count":app.search_match_count(),
        "first_render_layout":timings.first_render_layout})
}

/// One tab per target, or for `current` all targets as views of one tab,
/// with the search panel open in the mode's scope.
fn install_search_targets(
    app: &mut ScratchpadApp,
    mode: &str,
    targets: usize,
    bytes_per_target: usize,
) {
    let tabs = (0..targets)
        .map(|index| {
            WorkspaceTab::new(BufferState::new(
                format!("target-{index}.txt"),
                search_target_text(bytes_per_target),
                None,
            ))
        })
        .collect::<Vec<_>>();
    if mode == "current" {
        app.tab_manager.set_tabs(vec![one_tab_of(tabs)], 0);
    } else {
        app.tab_manager.set_tabs(tabs, 0);
    }
    app.open_search();
    app.set_search_scope(search_scope(mode));
}

fn search_target_text(bytes_per_target: usize) -> String {
    format!(
        "{}\nneedle\n",
        "x".repeat(bytes_per_target.saturating_sub(8))
    )
}

/// The first tab, with every other tab's buffer opened in it.
fn one_tab_of(tabs: Vec<WorkspaceTab>) -> WorkspaceTab {
    let mut tabs = tabs.into_iter();
    let mut tab = tabs.next().expect("nonempty targets");
    for other in tabs {
        let _ = tab.open_buffer_with_balanced_layout(other.buffers.buffer);
    }
    tab
}

fn search_scope(mode: &str) -> SearchScope {
    match mode {
        "active" => SearchScope::ActiveBuffer,
        "current" => SearchScope::ActiveWorkspaceTab,
        _ => SearchScope::AllOpenTabs,
    }
}

fn active_wrap_width(app: &ScratchpadApp) -> Option<f32> {
    app.tab_manager
        .active_tab()
        .and_then(|tab| tab.layout.view(tab.layout.active_view_id))
        .and_then(|view| view.layout_cache.latest_wrap_width())
}

/// The capacity counters and the active view's wrap width once the
/// workspace has rendered, before the query.
struct LayoutBaseline {
    metrics: CapacityMetricsSnapshot,
    wrap_width: Option<f32>,
}

impl LayoutBaseline {
    fn take(app: &ScratchpadApp) -> Self {
        let metrics = crate::app::capacity_metrics::capacity_metrics_snapshot();
        Self {
            metrics,
            wrap_width: active_wrap_width(app),
        }
    }
}

/// When the query's dispatch, first result, first rendered result and
/// completion arrived, each in nanoseconds after the query was entered,
/// and the layout work of the first rendered result.
struct SearchTimings {
    dispatch_ns: u128,
    first_result_ns: Option<u128>,
    first_render_ns: Option<u128>,
    first_render_layout: Value,
    completion_ns: u128,
}

/// Enters the query and polls the production search until it settles,
/// rendering the first poll that has results.
fn measure_search(
    app: &mut ScratchpadApp,
    ctx: &egui::Context,
    baseline: &LayoutBaseline,
) -> SearchTimings {
    let start = Instant::now();
    app.set_search_query("needle");
    app.poll_search();
    let mut timings = SearchTimings {
        dispatch_ns: start.elapsed().as_nanos(),
        first_result_ns: None,
        first_render_ns: None,
        first_render_layout: Value::Null,
        completion_ns: 0,
    };
    let deadline = start + Duration::from_secs(30);
    loop {
        app.poll_search();
        if timings.first_result_ns.is_none() && app.search_match_count() > 0 {
            render_first_results(app, ctx, start, baseline, &mut timings);
        }
        if !app.state.search_state.runtime.searching && !app.state.search_state.runtime.dirty {
            break;
        }
        assert!(Instant::now() < deadline, "search workflow timed out");
        std::thread::yield_now();
    }
    timings.completion_ns = start.elapsed().as_nanos();
    timings
}

fn render_first_results(
    app: &mut ScratchpadApp,
    ctx: &egui::Context,
    start: Instant,
    baseline: &LayoutBaseline,
    timings: &mut SearchTimings,
) {
    timings.first_result_ns = Some(start.elapsed().as_nanos());
    render_app(app, ctx);
    timings.first_render_ns = Some(start.elapsed().as_nanos());
    let after = crate::app::capacity_metrics::capacity_metrics_snapshot();
    let before = &baseline.metrics;
    timings.first_render_layout = json!({
        "word_wrap":app.state.app_settings.word_wrap(),
        "prepared_wrap_width":baseline.wrap_width,
        "result_wrap_width":active_wrap_width(app),
        "result_groups_rendered":after.search_result_groups_rendered.saturating_sub(before.search_result_groups_rendered),
        "result_groups_skipped":after.search_result_groups_skipped.saturating_sub(before.search_result_groups_skipped),
        "layout_jobs":after.layout_job_count.saturating_sub(before.layout_job_count),
        "layout_input_bytes":after.layout_input_bytes.saturating_sub(before.layout_input_bytes),
        "layout_time_ns":after.layout_time_ns.saturating_sub(before.layout_time_ns)});
}

/// Headless production paint/input during an injected writer pause. Ends at
/// tessellation; it does not measure GPU present or physical-device I/O latency.
pub fn run_live_text_bulk_profile(bytes: usize) -> Value {
    run_bulk_profile(bytes, false, 200)
}
/// UI responsiveness while real batches write against a populated 3 GiB store.
pub fn run_live_text_io_profile(bytes: usize) -> Value {
    run_bulk_profile(bytes, true, 200)
}
pub fn run_live_text_paste_profile(bytes: usize) -> Value {
    run_bulk_profile(bytes, false, 0)
}
/// The paste into a document whose lines end in CR LF, so every pasted line
/// feed is rewritten.
pub fn run_live_text_crlf_paste_profile(bytes: usize) -> Value {
    paste_profile(bytes, false, 0, "base\r\n")
}

/// The I/O stress run's seed and concurrent writes, each this many bytes.
const STRESS_BYTES: usize = 3 * 1024 * 1024 * 1024;
const WAL_SAMPLE_INTERVAL: Duration = Duration::from_millis(5);

/// Pastes `bytes` of fixture text into a focused editor while the store's
/// writer is paused (and, with `io_stress`, while 3 GiB is written beside a
/// 3 GiB seed), types once while the paste is prepared, and times every
/// frame until the text and the typing are published.
fn run_bulk_profile(bytes: usize, io_stress: bool, pause_ms: u64) -> Value {
    paste_profile(bytes, io_stress, pause_ms, "base")
}

fn paste_profile(bytes: usize, io_stress: bool, pause_ms: u64, base: &str) -> Value {
    super::support::with_isolated_app("live-text-bulk", |app| {
        let ctx = install_paste_target(app, base);
        let paste = PasteText::new(app, bytes);
        let store = app.state.persistence.session_store.clone();
        let handle = store.chunk_store_handle().expect("probe store");
        apply_paste_history_budget(app, io_stress);
        let resource_before = crate::profile::process_metrics::process_snapshot();
        let wal = FileSizePeakSampler::start(store.root().join("session.db-wal"));
        let writers = WriterLoad::start(&store, &handle, io_stress, pause_ms);
        let mut driver = FrameDriver::new(ctx);
        let preparation_before = crate::app::capacity_metrics::preparation_metrics();
        let started = Instant::now();
        let mut run = PasteRun::new(paste.text, io_stress, started);
        run_paste_frames(app, &mut driver, &mut run, &writers, &handle);
        let written = writers.join();
        verify_paste(app, &run, paste.chars, base);
        let flush_started = Instant::now();
        store.flush_text_chunks().expect("chunk flush");
        let flush_ns = flush_started.elapsed().as_nanos();
        let after = AfterFlush::collect(app, &handle, wal, resource_before);
        run.sort_frame_times();
        let mut profile = frame_report(&run, pause_ms, paste.bytes);
        profile["workflow_ns"] = json!(started.elapsed().as_nanos());
        record_publication(&mut profile, &run, flush_ns, &handle);
        record_storage(&mut profile, &store, &handle, after, &written, io_stress);
        let preparation =
            crate::app::capacity_metrics::preparation_metrics().since(preparation_before);
        extend_report(&mut profile, &preparation);
        extend_report(
            &mut profile,
            &serde_json::to_value(handle.admission_observation()).unwrap(),
        );
        profile["pending_bytes_at_publication"] = json!(run.publication_pending_bytes);
        // Preserve workflow_ns above: the original endpoint stops after NORMAL
        // flush. This extra explicit barrier is a separate diagnostic endpoint.
        let full = store
            .persist_profiled(app.tab_manager.tabs.as_slice(), 0, 16.0, false)
            .expect("explicit FULL manifest barrier");
        record_full_barrier(&mut profile, &full, started.elapsed().as_nanos());
        profile
    })
}

/// One focused document of `base`, rendered twice; returns the context the
/// measured frames run in.
fn install_paste_target(app: &mut ScratchpadApp, base: &str) -> egui::Context {
    let tab = WorkspaceTab::new(BufferState::new("bulk paste".into(), base.into(), None));
    app.tab_manager.set_tabs(vec![tab], 0);
    app.apply_history_budget_to_open_buffers();
    crate::app::app_state::workspace::request_focus_for_active_view(app);
    let ctx = egui::Context::default();
    crate::app::app_state::prepare_context_before_first_frame(app, &ctx);
    render_app(app, &ctx);
    render_app(app, &ctx);
    ctx
}

#[inline]
fn active_buffer(app: &ScratchpadApp) -> &BufferState {
    app.tab_manager.active_tab().unwrap().active_buffer()
}

#[inline]
fn is_preparing(app: &ScratchpadApp) -> bool {
    active_buffer(app).is_preparing_text()
}

/// The pasted fixture, its length in bytes, and its length in characters
/// once production paste has normalized each newline.
struct PasteText {
    text: String,
    bytes: usize,
    chars: usize,
}

impl PasteText {
    fn new(app: &ScratchpadApp, bytes: usize) -> Self {
        let text = crate::profile::fixtures::text(bytes, 0x3388_121a);
        let line_ending_chars = active_buffer(app)
            .document()
            .preferred_line_ending_str()
            .chars()
            .count();
        // Fixtures contain LF; production paste normalizes each newline to the
        // document's preferred ending (CRLF by default on Windows).
        let chars = text
            .chars()
            .map(|ch| if ch == '\n' { line_ending_chars } else { 1 })
            .sum();
        Self {
            bytes: text.len(),
            chars,
            text,
        }
    }
}

fn apply_paste_history_budget(app: &mut ScratchpadApp, io_stress: bool) {
    if io_stress {
        app.state.app_settings.history.budget = crate::app::domain::TextHistoryBudget {
            aggregate_byte_budget: 16 * 1024 * 1024,
            per_file_byte_budget: 4 * 1024 * 1024,
            derived_from_memory: false,
        };
    }
    app.apply_history_budget_to_open_buffers();
}

/// Polls a file's length on its own thread every [`WAL_SAMPLE_INTERVAL`]
/// and keeps the largest; the thread stops when the sampler finishes or drops.
struct FileSizePeakSampler {
    peak: Arc<AtomicU64>,
    done: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl FileSizePeakSampler {
    fn start(path: std::path::PathBuf) -> Self {
        let peak = Arc::new(AtomicU64::new(0));
        let done = Arc::new(AtomicBool::new(false));
        let thread = {
            let peak = peak.clone();
            let done = done.clone();
            std::thread::spawn(move || {
                while !done.load(Ordering::Acquire) {
                    if let Ok(metadata) = std::fs::metadata(&path) {
                        peak.fetch_max(metadata.len(), Ordering::Relaxed);
                    }
                    std::thread::sleep(WAL_SAMPLE_INTERVAL);
                }
            })
        };
        Self {
            peak,
            done,
            thread: Some(thread),
        }
    }

    /// Stops sampling and returns the largest length seen.
    fn finish(mut self) -> u64 {
        self.done.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.join().expect("WAL sampler");
        }
        self.peak.load(Ordering::Relaxed)
    }
}

impl Drop for FileSizePeakSampler {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

type StressWrite = std::thread::JoinHandle<std::io::Result<Vec<Arc<Chunk>>>>;

/// The store's writer during the measured frames: paused for the pause
/// window and, with I/O stress, writing 3 GiB beside a 3 GiB seed.
struct WriterLoad {
    seed: Option<Vec<Arc<Chunk>>>,
    seed_batch_timing: (u64, u64, u64),
    stress: Option<StressWrite>,
    pause: std::thread::JoinHandle<std::io::Result<()>>,
}

/// What the writers wrote, kept alive until the report is complete.
struct WrittenChunks {
    _stress: Option<Vec<Arc<Chunk>>>,
    _seed: Option<Vec<Arc<Chunk>>>,
    seed_batch_timing: (u64, u64, u64),
}

impl WriterLoad {
    fn start(
        store: &SessionStore,
        handle: &ChunkStoreHandle,
        io_stress: bool,
        pause_ms: u64,
    ) -> Self {
        let seed = io_stress.then(|| {
            store
                .profile_seed_text(STRESS_BYTES, 0x8172_3719_aa12)
                .expect("3 GiB stress seed")
        });
        let seed_batch_timing = handle.write_timing();
        handle.reset_write_timing();
        let stress = io_stress.then(|| {
            let writing = store.clone();
            std::thread::spawn(move || writing.profile_seed_text(STRESS_BYTES, 0x7119_4472_bb38))
        });
        let pause = store
            .profile_pause_writer(Duration::from_millis(pause_ms))
            .expect("writer pause");
        Self {
            seed,
            seed_batch_timing,
            stress,
            pause,
        }
    }

    fn is_paused(&self) -> bool {
        !self.pause.is_finished()
    }

    fn is_finished(&self) -> bool {
        self.pause.is_finished()
            && self
                .stress
                .as_ref()
                .is_none_or(std::thread::JoinHandle::is_finished)
    }

    fn join(self) -> WrittenChunks {
        self.pause
            .join()
            .expect("pause task")
            .expect("pause result");
        let stress = self.stress.map(|thread| {
            thread
                .join()
                .expect("stress thread")
                .expect("stress writes")
        });
        WrittenChunks {
            _stress: stress,
            _seed: self.seed,
            seed_batch_timing: self.seed_batch_timing,
        }
    }
}

/// The context and frame every measured frame runs with.
struct FrameDriver {
    ctx: egui::Context,
    frame: eframe::Frame,
}

impl FrameDriver {
    fn new(ctx: egui::Context) -> Self {
        Self {
            ctx,
            frame: eframe::Frame::_new_kittest(),
        }
    }

    /// One production frame from raw input to tessellation, timed; notes
    /// whether the input hook left the paste preparing.
    fn timed_frame(
        &mut self,
        app: &mut ScratchpadApp,
        events: Vec<egui::Event>,
        saw_preparing: &mut bool,
    ) -> u128 {
        let ctx = &self.ctx;
        let frame = &mut self.frame;
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            events,
            ..Default::default()
        };
        let timer = Instant::now();
        App::raw_input_hook(app, ctx, &mut input);
        *saw_preparing |= is_preparing(app);
        assert!(!input.events.iter().any(|event|matches!(event,egui::Event::Paste(text) if text.len()>=crate::app::domain::buffer::BULK_TEXT_BYTES)),"focused editor paste must be moved before egui's begin-pass copy");
        let mut output = ctx.run_ui(input, |ui| {
            App::logic(app, ui.ctx(), frame);
            egui::CentralPanel::default().show(ui, |ui| App::ui(app, ui, frame));
        });
        let _primitives =
            ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
        output.textures_delta.clear();
        timer.elapsed().as_nanos()
    }
}

/// The measured frames' state: their times, the input the next frame sends,
/// and when the paste and the typing queued during it were published.
struct PasteRun {
    io_stress: bool,
    started: Instant,
    durations: Vec<u128>,
    paused: Vec<u128>,
    events: Vec<egui::Event>,
    queued_typing: bool,
    saw_preparing: bool,
    publication_ns: Option<u128>,
    publication_pending_bytes: Option<usize>,
}

impl PasteRun {
    fn new(text: String, io_stress: bool, started: Instant) -> Self {
        Self {
            io_stress,
            started,
            durations: Vec::new(),
            paused: Vec::new(),
            events: vec![egui::Event::Text("prefix".into()), egui::Event::Paste(text)],
            queued_typing: false,
            saw_preparing: false,
            publication_ns: None,
            publication_pending_bytes: None,
        }
    }

    /// Records one frame and queues what the next frame sends: a typed
    /// character once preparation is seen and, under I/O stress, a scroll
    /// every eighth frame after it. True once the paste and the typing are
    /// published and nothing is queued.
    fn record_frame(
        &mut self,
        app: &ScratchpadApp,
        elapsed: u128,
        was_paused: bool,
        handle: &ChunkStoreHandle,
    ) -> bool {
        self.durations.push(elapsed);
        if was_paused {
            self.paused.push(elapsed);
        }
        let preparing = is_preparing(app);
        self.saw_preparing |= preparing;
        self.queue_typing();
        let prepared = self.saw_preparing && !preparing;
        if self.is_published(prepared) {
            self.note_publication(handle);
        }
        self.queue_scroll(prepared);
        self.is_published(prepared)
    }

    /// Types one character once the paste is seen preparing.
    fn queue_typing(&mut self) {
        if self.saw_preparing && !self.queued_typing {
            self.events.push(egui::Event::Text("t".into()));
            self.queued_typing = true;
        }
    }

    /// Under I/O stress, scrolls every eighth frame once the paste is prepared.
    fn queue_scroll(&mut self, prepared: bool) {
        if self.io_stress && prepared && self.durations.len().is_multiple_of(8) {
            self.events.push(scroll_event());
        }
    }

    /// The paste is prepared, the typing was sent, and nothing is queued.
    fn is_published(&self, prepared: bool) -> bool {
        prepared && self.queued_typing && self.events.is_empty()
    }

    /// Notes the first frame that published the paste and the typing.
    fn note_publication(&mut self, handle: &ChunkStoreHandle) {
        let started = self.started;
        self.publication_ns
            .get_or_insert_with(|| started.elapsed().as_nanos());
        self.publication_pending_bytes
            .get_or_insert_with(|| handle.pending_bytes());
    }

    fn sort_frame_times(&mut self) {
        self.durations.sort_unstable();
        self.paused.sort_unstable();
    }
}

fn scroll_event() -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        phase: egui::TouchPhase::Move,
        delta: egui::vec2(0., -20_000.),
        modifiers: egui::Modifiers::NONE,
    }
}

/// Runs frames 2 ms apart until the paste and the typing are published and
/// the writers have finished.
fn run_paste_frames(
    app: &mut ScratchpadApp,
    driver: &mut FrameDriver,
    run: &mut PasteRun,
    writers: &WriterLoad,
    handle: &ChunkStoreHandle,
) {
    loop {
        let was_paused = writers.is_paused();
        let events = std::mem::take(&mut run.events);
        let elapsed = driver.timed_frame(app, events, &mut run.saw_preparing);
        let published = run.record_frame(app, elapsed, was_paused, handle);
        if published && writers.is_finished() {
            break;
        }
        assert!(
            run.started.elapsed() < Duration::from_secs(30),
            "bulk workflow timed out"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The paste and the typing during its preparation both survive, in order.
fn verify_paste(app: &ScratchpadApp, run: &PasteRun, expected_chars: usize, base: &str) {
    assert!(run.saw_preparing && run.queued_typing);
    let tree = active_buffer(app).document().piece_tree();
    assert_eq!(
        tree.len_chars(),
        expected_chars + 7 + base.len(),
        "paste and input during preparation must both survive"
    );
    let tail = tree.extract_range(expected_chars + 6..tree.len_chars());
    assert_eq!(tail, format!("t{base}"));
    assert_eq!(tree.extract_range(0..6), "prefix");
}

/// Observations taken after the flush, before the report.
struct AfterFlush {
    wal_peak: u64,
    resources: crate::profile::process_metrics::ProcessMeasurement,
    cache_bytes: usize,
    tail_bytes: usize,
}

impl AfterFlush {
    fn collect(
        app: &ScratchpadApp,
        handle: &ChunkStoreHandle,
        wal: FileSizePeakSampler,
        resource_before: crate::profile::process_metrics::ProcessSnapshot,
    ) -> Self {
        let wal_peak = wal.finish();
        let resources = crate::profile::process_metrics::ProcessMeasurement::between(
            resource_before,
            crate::profile::process_metrics::process_snapshot(),
        );
        Self {
            wal_peak,
            resources,
            cache_bytes: handle.cached_bytes(),
            tail_bytes: active_buffer(app).document().piece_tree().ram_tail_bytes(),
        }
    }
}

fn frame_report(run: &PasteRun, pause_ms: u64, bytes: usize) -> Value {
    let durations = &run.durations;
    json!({"scope":"production logic/input/layout/tessellation", "writer_pause_ms":pause_ms,
        "bytes":bytes,"frames":durations.len(),"frame_p50_ns":durations[durations.len()/2],
        "frame_p99_ns":durations[(durations.len()*99).div_ceil(100)-1],"frame_max_ns":durations.last(),
        "writer_paused_frames":run.paused.len(),"writer_paused_frame_max_ns":run.paused.last()})
}

fn record_publication(
    profile: &mut Value,
    run: &PasteRun,
    flush_ns: u128,
    handle: &ChunkStoreHandle,
) {
    set_fields(
        profile,
        [
            (
                "publication_ns",
                json!(run.publication_ns.expect("published text and queued input")),
            ),
            ("post_publication_flush_ns", json!(flush_ns)),
            (
                "publication_endpoint",
                json!("published_text_and_queued_input_tessellated"),
            ),
            ("peak_pending_bytes", json!(handle.peak_pending_bytes())),
            (
                "pending_flow_threshold_bytes",
                json!(crate::app::services::chunk_store::BULK_PENDING_BYTES),
            ),
            ("queued_typing_preserved", json!(true)),
        ],
    );
}

fn record_storage(
    profile: &mut Value,
    store: &SessionStore,
    handle: &ChunkStoreHandle,
    after: AfterFlush,
    written: &WrittenChunks,
    io_stress: bool,
) {
    let stress_bytes = if io_stress { STRESS_BYTES as u64 } else { 0 };
    let file_bytes = |name| {
        std::fs::metadata(store.root().join(name))
            .map(|metadata| metadata.len())
            .ok()
    };
    set_fields(
        profile,
        [
            ("io_stress", json!(io_stress)),
            ("concurrent_write_bytes", json!(stress_bytes)),
            ("process_resources", json!(after.resources)),
            ("database_bytes", json!(file_bytes("session.db"))),
            ("wal_bytes_after_flush", json!(file_bytes("session.db-wal"))),
            ("wal_peak_sampled_bytes", json!(after.wal_peak)),
            (
                "wal_peak_sample_interval_ms",
                json!(WAL_SAMPLE_INTERVAL.as_millis()),
            ),
            ("cache_bytes", json!(after.cache_bytes)),
            ("tail_bytes", json!(after.tail_bytes)),
            ("seed_bytes", json!(stress_bytes)),
            ("batch_timing", json!(handle.write_timing())),
            ("seed_batch_timing", json!(written.seed_batch_timing)),
            ("measured_batch_overruns", json!(handle.write_timing().2)),
        ],
    );
}

/// Sets each field in turn, as building them in one object literal would.
fn set_fields<const N: usize>(profile: &mut Value, fields: [(&str, Value); N]) {
    for (key, value) in fields {
        profile[key] = value;
    }
}

fn extend_report(profile: &mut Value, fields: &Value) {
    profile
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
}

fn record_full_barrier(
    profile: &mut Value,
    full: &crate::app::services::session_store::SessionPersistProfile,
    timestamp_ns: u128,
) {
    // A successful unchanged persist reuses the prior FULL snapshot. Its actual
    // commit time is unknown here; barrier completion is only an upper bound.
    assert!(full.transaction_committed || full.manifest_write_ns == 0);
    profile["full_barrier_completed_timestamp_ns"] = json!(timestamp_ns);
    profile["full_commit_timestamp_ns"] = if full.transaction_committed {
        json!(timestamp_ns)
    } else {
        Value::Null
    };
    profile["full_barrier_scope"] = json!("explicit_probe_barrier_after_normal_flush");
    profile["full_barrier_transaction_committed"] = json!(full.transaction_committed);
    profile["full_barrier_previous_snapshot_reused"] = json!(!full.transaction_committed);
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_already_committed_snapshot_has_no_invented_full_commit_timestamp() {
        use crate::app::domain::{BufferState, WorkspaceTab};
        let root = tempfile::tempdir().unwrap();
        let store =
            crate::app::services::session_store::SessionStore::new(root.path().to_path_buf());
        let tabs = vec![WorkspaceTab::new(BufferState::new(
            "barrier".into(),
            "exact λ".into(),
            None,
        ))];
        let mut profile = serde_json::json!({"publication_ns":1});
        let committed = store.persist_profiled(&tabs, 0, 16.0, false).unwrap();
        super::record_full_barrier(&mut profile, &committed, 2);
        assert_eq!(profile["full_commit_timestamp_ns"], 2);
        let reused = store.persist_profiled(&tabs, 0, 16.0, false).unwrap();
        super::record_full_barrier(&mut profile, &reused, 3);
        assert_eq!(profile["full_barrier_previous_snapshot_reused"], true);
        assert_eq!(profile["full_barrier_completed_timestamp_ns"], 3);
        assert!(profile["full_commit_timestamp_ns"].is_null());
        assert!(crate::profile::outcomes::memory(&profile)["full_commit_timestamp_ns"].is_null());
    }
    #[test]
    fn production_paste_finishes_without_an_injected_writer_pause() {
        let profile = super::run_live_text_paste_profile(8 * super::super::MB);
        assert_eq!(profile["writer_pause_ms"], 0);
        assert_eq!(profile["queued_typing_preserved"], true);
        let publication = profile["publication_ns"].as_u64().unwrap();
        let workflow = profile["workflow_ns"].as_u64().unwrap();
        assert!(publication > 0 && publication <= workflow);
        assert!(
            profile["full_barrier_transaction_committed"] == true
                || profile["full_barrier_previous_snapshot_reused"] == true
        );
        assert!(
            profile["full_barrier_completed_timestamp_ns"]
                .as_u64()
                .unwrap()
                >= workflow
        );
        assert!(profile["post_publication_flush_ns"].as_u64().unwrap() <= workflow - publication);
        assert_eq!(
            profile["publication_endpoint"],
            "published_text_and_queued_input_tessellated"
        );
        // The performance lens compares these fields across commits.
        assert_eq!(field_names(&profile), BULK_PROFILE_FIELDS);
        assert_eq!(profile["wal_peak_sample_interval_ms"], 5);
        assert_eq!(profile["concurrent_write_bytes"], 0);
    }

    const BULK_PROFILE_FIELDS: [&str; 45] = [
        "batch_timing",
        "bytes",
        "cache_bytes",
        "concurrent_write_bytes",
        "database_bytes",
        "frame_max_ns",
        "frame_p50_ns",
        "frame_p99_ns",
        "frames",
        "full_barrier_completed_timestamp_ns",
        "full_barrier_previous_snapshot_reused",
        "full_barrier_scope",
        "full_barrier_transaction_committed",
        "full_commit_timestamp_ns",
        "io_stress",
        "measured_batch_overruns",
        "peak_pending_bytes",
        "pending_bytes_at_publication",
        "pending_flow_threshold_bytes",
        "policy_available_memory_bytes",
        "policy_failure_limit_bytes",
        "policy_memory_pressure",
        "post_publication_flush_ns",
        "prepare_completed",
        "prepare_inspection_ns",
        "prepare_mutation_ns",
        "prepare_normalization_ns",
        "prepare_store_binding_ns",
        "prepare_timing_scope",
        "prepare_total_ns",
        "process_resources",
        "publication_endpoint",
        "publication_ns",
        "queued_typing_preserved",
        "scope",
        "seed_batch_timing",
        "seed_bytes",
        "tail_bytes",
        "wal_bytes_after_flush",
        "wal_peak_sample_interval_ms",
        "wal_peak_sampled_bytes",
        "workflow_ns",
        "writer_pause_ms",
        "writer_paused_frame_max_ns",
        "writer_paused_frames",
    ];

    #[test]
    fn production_search_measures_delivery_and_tessellation_with_correct_results() {
        // The sample reads the capacity counters around its first render.
        let _metrics = crate::app::capacity_metrics::metrics_test_guard();
        for mode in ["active", "current", "all"] {
            let sample = super::search_workflow_sample(mode, 2, 1024);
            assert!(
                sample["first_result"].as_u64().unwrap()
                    <= sample["first_render"].as_u64().unwrap()
            );
            assert!(
                sample["first_render"].as_u64().unwrap() <= sample["completion"].as_u64().unwrap()
            );
            let expected = if mode == "active" { 1 } else { 2 };
            assert_eq!(sample["match_count"], expected);
            assert_eq!(sample["actual_total_bytes"], 2048);
            // The performance lens compares these fields across commits.
            assert_eq!(field_names(&sample), SEARCH_SAMPLE_FIELDS);
            assert_eq!(
                field_names(&sample["first_render_layout"]),
                FIRST_RENDER_LAYOUT_FIELDS
            );
        }
    }

    const SEARCH_SAMPLE_FIELDS: [&str; 8] = [
        "actual_total_bytes",
        "completion",
        "dispatch",
        "first_render",
        "first_render_layout",
        "first_result",
        "match_count",
        "setup_elapsed_ns",
    ];

    const FIRST_RENDER_LAYOUT_FIELDS: [&str; 8] = [
        "layout_input_bytes",
        "layout_jobs",
        "layout_time_ns",
        "prepared_wrap_width",
        "result_groups_rendered",
        "result_groups_skipped",
        "result_wrap_width",
        "word_wrap",
    ];

    fn field_names(object: &serde_json::Value) -> Vec<&str> {
        object
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect()
    }
}
