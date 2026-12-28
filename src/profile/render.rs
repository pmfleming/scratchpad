use super::support::{
    build_balanced_tile_tab, install_profile_tab, plain_text_of_size, sum_profile_iterations,
    unique_profile_session_root,
};
use crate::ScratchpadApp;
use crate::app::app_state::prepare_context_before_first_frame;
use crate::app::capacity_metrics::{
    CapacityMetricsSnapshot, capacity_metrics_snapshot, reset_capacity_metrics,
};
use crate::app::domain::{BufferState, SearchHighlightState};
use crate::app::services::session_store::SessionStore;
use crate::app::ui::editor_content::{EditorHighlightStyle, build_layouter};
use eframe::{App, egui};
use std::hint::black_box;
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
pub struct RenderPreparationSample {
    pub elapsed_ns: u128,
    pub primitive_count: usize,
    pub vertex_count: usize,
}

pub struct UiRenderFrameHarness {
    app: ScratchpadApp,
    ctx: egui::Context,
    frame: eframe::Frame,
    /// Declared after `app`, so it is removed after the app has shut down:
    /// the app's last diagnostics would otherwise recreate it.
    _session_root: OwnedSessionRoot,
    frame_index: usize,
}

/// A profile app's session directory, removed when dropped.
struct OwnedSessionRoot(std::path::PathBuf);

impl Drop for OwnedSessionRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl UiRenderFrameHarness {
    pub fn new(bytes: usize) -> Self {
        let session_root = unique_profile_session_root("ui-render-frame-harness");
        let mut app = profile_app(&session_root);
        if bytes > 16 * super::MB {
            let buffer = store_backed_profile_buffer(&app, &session_root, bytes);
            install_profile_tab(
                &mut app,
                crate::app::domain::WorkspaceTab::new(buffer),
                |_| (),
            );
        } else {
            install_profile_tab(&mut app, build_balanced_tile_tab(0, 1, bytes), |_| ());
        }
        Self::from_app(app, session_root)
    }

    /// Wrap an app whose workspace is already installed. The harness owns
    /// `session_root` and removes it on drop.
    pub(super) fn from_app(mut app: ScratchpadApp, session_root: std::path::PathBuf) -> Self {
        if let Some(tab) = app.tab_manager.active_tab_mut() {
            tab.layout.set_line_numbers_visible(true);
        }
        let ctx = egui::Context::default();
        prepare_context_before_first_frame(&mut app, &ctx);
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        let frame = eframe::Frame::_new_kittest();
        Self {
            app,
            ctx,
            frame,
            _session_root: OwnedSessionRoot(session_root),
            frame_index: 0,
        }
    }

    pub fn run_frame(&mut self) -> u128 {
        self.run_with_input(egui::RawInput::default())
    }

    pub(crate) fn run_scroll_frame(&mut self) -> u128 {
        let input = self.scroll_input();
        self.run_with_input(input)
    }

    /// Measure from construction of a realistic wheel event through app update,
    /// layout, paint command generation, and egui tessellation. GPU submission,
    /// swap, compositor work, and present are deliberately outside this scope.
    pub fn run_event_to_tessellation_scroll_frame(&mut self) -> RenderPreparationSample {
        self.run_event_to_tessellation_frame(Self::scroll_input)
    }

    /// The scroll frame's measured scope for any input: `build_input` runs
    /// inside the timed interval, then update, layout, paint and tessellation.
    pub(super) fn run_event_to_tessellation_frame(
        &mut self,
        build_input: impl FnOnce(&Self) -> egui::RawInput,
    ) -> RenderPreparationSample {
        let started_at = Instant::now();
        let input = build_input(self);
        let mut output = self.run_ui_with_input(input);
        let shapes = std::mem::take(&mut output.shapes);
        let primitives = self.ctx.tessellate(shapes, output.pixels_per_point);
        output.textures_delta.clear();
        let vertex_count = primitives
            .iter()
            .map(|primitive| match &primitive.primitive {
                egui::epaint::Primitive::Mesh(mesh) => mesh.vertices.len(),
                egui::epaint::Primitive::Callback(_) | egui::epaint::Primitive::Clear(_) => 0,
            })
            .sum();
        RenderPreparationSample {
            elapsed_ns: started_at.elapsed().as_nanos(),
            primitive_count: primitives.len(),
            vertex_count,
        }
    }

    fn scroll_input(&self) -> egui::RawInput {
        self.scroll_input_at(egui::pos2(640.0, 360.0))
    }

    /// A wheel event over `pointer`, reversing direction every 30 frames.
    pub(super) fn scroll_input_at(&self, pointer: egui::Pos2) -> egui::RawInput {
        let direction = if (self.frame_index / 30).is_multiple_of(2) {
            -1.0
        } else {
            1.0
        };
        self.wheel_input_at(pointer, 96.0 * direction)
    }

    /// The wheel turned by `distance` points over `pointer`; less than nothing
    /// scrolls down.
    pub(super) fn wheel_input_at(&self, pointer: egui::Pos2, distance: f32) -> egui::RawInput {
        let mut input = self.timed_input(PROFILE_SCREEN_SIZE);
        input.events.push(egui::Event::PointerMoved(pointer));
        input.events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Unknown,
            delta: egui::vec2(0.0, distance),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::default(),
        });
        input
    }

    /// Raw input for the current frame at 120 Hz pacing and the given screen size.
    pub(super) fn timed_input(&self, screen_size: egui::Vec2) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, screen_size)),
            time: Some(self.frame_index as f64 / 120.0),
            predicted_dt: 1.0 / 120.0,
            ..Default::default()
        }
    }

    /// An untimed pass that draws nothing, so egui drops every galley it had
    /// cached for earlier frames (its font atlas stays).
    pub(super) fn run_empty_pass(&mut self) {
        let input = self.timed_input(PROFILE_SCREEN_SIZE);
        let mut output = self.ctx.run_ui(input, |_| {});
        output.textures_delta.clear();
        self.frame_index += 1;
    }

    /// Run one frame outside any measurement, for setup such as focusing.
    pub(super) fn run_untimed_frame(&mut self, input: egui::RawInput) {
        let _ = self.run_with_input(input);
    }

    pub(super) fn app(&self) -> &ScratchpadApp {
        &self.app
    }

    pub(super) fn app_mut(&mut self) -> &mut ScratchpadApp {
        &mut self.app
    }

    pub(super) fn ctx(&self) -> &egui::Context {
        &self.ctx
    }

    fn run_with_input(&mut self, input: egui::RawInput) -> u128 {
        let started_at = Instant::now();
        let mut output = self.run_ui_with_input(input);
        // This CPU-only harness has no renderer to apply texture uploads. Mark
        // them intentionally consumed so debug benchmark teardown remains valid.
        output.textures_delta.clear();
        started_at.elapsed().as_nanos()
    }

    fn run_ui_with_input(&mut self, input: egui::RawInput) -> egui::FullOutput {
        let output = self.ctx.run_ui(input, |ui| {
            App::logic(&mut self.app, ui.ctx(), &mut self.frame);
            egui::CentralPanel::default().show(ui, |ui| {
                App::ui(&mut self.app, ui, &mut self.frame);
            });
        });
        self.frame_index += 1;
        output
    }
}

/// The window size every frame harness renders at.
pub(super) const PROFILE_SCREEN_SIZE: egui::Vec2 = egui::vec2(1280.0, 720.0);

pub(super) fn profile_app(session_root: &std::path::Path) -> ScratchpadApp {
    let session_store = SessionStore::new(session_root.to_path_buf());
    let mut app = ScratchpadApp::with_session_store(session_store);
    app.set_session_persist_on_drop(false);
    app
}

/// Write the versioned fixture to disk and open it through the production
/// store-backed read, as a large file opened from disk is.
pub(super) fn store_backed_profile_buffer(
    app: &ScratchpadApp,
    session_root: &std::path::Path,
    bytes: usize,
) -> BufferState {
    let path = session_root.join("frame-fixture.txt");
    std::fs::create_dir_all(session_root).unwrap();
    crate::profile::fixtures::write(&path, bytes).unwrap();
    store_backed_buffer_from_path(app, &path)
}

/// Open an existing file through the production store-backed read.
pub(super) fn store_backed_buffer_from_path(
    app: &ScratchpadApp,
    path: &std::path::Path,
) -> BufferState {
    store_backed_buffer(&app.state.persistence.session_store, path)
}

/// [`store_backed_buffer_from_path`] over a store with no app.
pub(super) fn store_backed_buffer(store: &SessionStore, path: &std::path::Path) -> BufferState {
    use crate::app::services::file_service::FileService;
    let content =
        FileService::read_file_in_store(path, store.chunk_store_handle().unwrap()).unwrap();
    FileService::build_buffer_from_file_content(path, content, None)
}

pub fn run_ui_render_frame_profile(bytes: usize, iterations: usize) -> u128 {
    let mut harness = UiRenderFrameHarness::new(bytes);
    reset_capacity_metrics();
    (0..iterations).map(|_| harness.run_frame()).sum()
}

pub fn ui_render_frame_metrics(bytes: usize, iterations: usize) -> CapacityMetricsSnapshot {
    let mut harness = UiRenderFrameHarness::new(bytes);
    for _ in 0..30 {
        let _ = harness.run_frame();
    }
    reset_capacity_metrics();
    for _ in 0..iterations {
        let _ = harness.run_frame();
    }
    capacity_metrics_snapshot()
}

pub fn ui_scroll_frame_metrics(bytes: usize, iterations: usize) -> CapacityMetricsSnapshot {
    let mut harness = UiRenderFrameHarness::new(bytes);
    for _ in 0..30 {
        let _ = harness.run_scroll_frame();
    }
    reset_capacity_metrics();
    for _ in 0..iterations {
        let _ = harness.run_scroll_frame();
    }
    capacity_metrics_snapshot()
}

pub fn run_document_snapshot_profile(bytes: usize, iterations: usize) -> usize {
    let buffer = BufferState::new(
        "document_snapshot_profile.txt".to_owned(),
        plain_text_of_size(bytes),
        None,
    );

    sum_profile_iterations(iterations, || {
        let snapshot = buffer.document_snapshot();
        black_box(snapshot.len_chars() + snapshot.revision() as usize)
    })
}

pub fn run_viewport_extraction_profile(bytes: usize, iterations: usize) -> usize {
    let buffer = BufferState::new(
        "viewport_extraction_profile.txt".to_owned(),
        plain_text_of_size(bytes),
        None,
    );
    let viewport_lines = 48usize;
    let overscan_lines = 12usize;
    let line_step = 17usize;
    let line_count = buffer.line_count().max(1);
    let mut line_start = 0usize;
    let tree = buffer.document().piece_tree().clone();

    sum_profile_iterations(iterations, || {
        let end = (line_start + viewport_lines + overscan_lines).min(line_count);
        let start_char = if line_start < line_count {
            tree.line_info(line_start).start_char
        } else {
            tree.len_chars()
        };
        let end_char = if end < line_count {
            tree.line_info(end).start_char
        } else {
            tree.len_chars()
        };
        let extracted = tree.extract_range(start_char..end_char);

        line_start = if end >= line_count {
            0
        } else {
            (line_start + line_step).min(line_count.saturating_sub(1))
        };

        black_box(extracted.len() + end_char.saturating_sub(start_char))
    })
}

pub fn run_scroll_stress_profile(bytes: usize, iterations: usize) -> usize {
    let buffer = BufferState::new(
        "scroll_stress_profile.txt".to_owned(),
        plain_text_of_size(bytes),
        None,
    );
    let tree = buffer.document().piece_tree().clone();
    let line_count = buffer.line_count().max(1);
    let viewport_lines = 48usize;
    let overscan_lines = 12usize;
    let line_step = 17usize;
    let mut line_start = 0usize;
    let ctx = egui::Context::default();
    let font_id = egui::FontId::monospace(15.0);
    let highlight_style =
        EditorHighlightStyle::new(egui::Color32::from_rgb(90, 146, 214), egui::Color32::WHITE);

    sum_profile_iterations(iterations, || {
        let end = (line_start + viewport_lines + overscan_lines).min(line_count);
        let start_char = if line_start < line_count {
            tree.line_info(line_start).start_char
        } else {
            tree.len_chars()
        };
        let end_char = if end < line_count {
            tree.line_info(end).start_char
        } else {
            tree.len_chars()
        };
        let visible_text = tree.extract_range(start_char..end_char);
        let visible_char_len = visible_text.chars().count();
        let highlight_start = (visible_char_len / 7).max(1);
        let highlight_end = (highlight_start + 48).min(visible_char_len);
        let selection_start = (visible_char_len / 3).max(1);
        let selection_end = (selection_start + 96).min(visible_char_len);
        let mut search_highlights = SearchHighlightState::default();
        if highlight_start < highlight_end {
            search_highlights
                .ranges
                .push(highlight_start..highlight_end);
            search_highlights.active_range_index = Some(0);
        }
        let selection = (selection_start < selection_end).then_some(selection_start..selection_end);

        let mut total_rows = 0usize;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let mut layouter = build_layouter(
                    font_id.clone(),
                    false,
                    egui::Color32::WHITE,
                    highlight_style,
                    search_highlights.clone(),
                    selection.clone(),
                );

                let galley = layouter(ui, &visible_text, 980.0);
                total_rows += galley.rows.len().max(1);
            });
        });
        output.textures_delta.clear();

        line_start = if end >= line_count {
            0
        } else {
            (line_start + line_step).min(line_count.saturating_sub(1))
        };

        total_rows
    })
}

pub fn run_paste_stress_profile(
    base_bytes: usize,
    insert_bytes: usize,
    iterations: usize,
) -> usize {
    let base_text = plain_text_of_size(base_bytes);
    let insert_text = plain_text_of_size(insert_bytes);
    let insert_char_count = insert_text.chars().count();

    let mut buffer = BufferState::new("paste_stress_profile.txt".to_owned(), base_text, None);

    sum_profile_iterations(iterations, || {
        let midpoint = buffer.document().piece_tree().len_chars() / 2;
        let _ = insert_char_count;
        buffer.document_mut().insert_direct(midpoint, &insert_text);
        buffer.refresh_text_metadata();
        black_box(buffer.line_count() + buffer.document().piece_tree().len_bytes())
    })
}
