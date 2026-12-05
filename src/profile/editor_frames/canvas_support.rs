//! Driving the whole app (tile, scroll area, editor) with wheel, key and
//! pointer input, and reading back the canvas, the scroll offsets, the wrap
//! width and the caret, for the sideways-scrolling tests.
use super::super::render::profile_app;
use super::super::support::{install_profile_tab, unique_profile_session_root};
use super::{EditorFrameHarness, EditorFrameInteraction};
use crate::ScratchpadApp;
use crate::app::domain::{BufferState, EditorViewState, WorkspaceTab};
use crate::app::ui::scrolling::{DisplayRow, DisplaySnapshot};
use eframe::egui;

/// A harness over one tab holding `text`, after `configure` has set up the
/// app (settings such as word wrap and padding). With `markdown`, Markdown
/// is on and its fence index is complete before this returns.
pub(super) fn harness_with(
    text: &str,
    markdown: bool,
    configure: impl FnOnce(&mut ScratchpadApp),
) -> EditorFrameHarness {
    let session_root = unique_profile_session_root("editor-canvas");
    let mut app = profile_app(&session_root);
    configure(&mut app);
    let mut buffer = BufferState::new("canvas.md".to_owned(), text.to_owned(), None);
    buffer.markdown = markdown;
    install_profile_tab(&mut app, WorkspaceTab::new(buffer), |_| ());
    let mut harness = EditorFrameHarness::from_app(app, session_root, EditorFrameInteraction::Idle);
    if markdown {
        harness.wait_for_fence_index();
    }
    harness
}

pub(super) fn view(harness: &EditorFrameHarness) -> &EditorViewState {
    harness
        .app()
        .tab_manager
        .active_tab()
        .and_then(|tab| tab.layout.active_view())
        .expect("active view")
}

pub(super) fn buffer(harness: &EditorFrameHarness) -> &BufferState {
    let tab = harness.app().tab_manager.active_tab().expect("tab");
    tab.buffer_for_view(view(harness).id).expect("buffer")
}

/// The scroll state of the active view after the last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Canvas {
    /// Width of the scroll content (the gutter, the editor and padding).
    pub(super) width: f32,
    /// Width of the visible pane.
    pub(super) viewport: f32,
    pub(super) x: f32,
    pub(super) y: f32,
}

pub(super) fn canvas(harness: &EditorFrameHarness) -> Canvas {
    let view = view(harness);
    let offset = view.editor_pixel_offset_resolved(buffer(harness));
    Canvas {
        width: view.scroll.extent().max_line_width,
        viewport: view.scroll.metrics().viewport_rect.width(),
        x: view.scroll.horizontal_px(),
        y: offset.y,
    }
}

/// The wrap width of the layout drawn last.
pub(super) fn wrap_width(harness: &EditorFrameHarness) -> f32 {
    view(harness)
        .layout_cache
        .newest_wrap_width()
        .expect("a layout")
}

/// Each display row's document char range and top, from the snapshot the
/// gutter and scrolling use.
pub(super) fn rows(snapshot: &DisplaySnapshot) -> Vec<(Option<std::ops::Range<u32>>, Option<f32>)> {
    (0..snapshot.row_count())
        .map(|row| {
            (
                snapshot.row_char_range(DisplayRow(row)),
                snapshot.row_top(DisplayRow(row)),
            )
        })
        .collect()
}

pub(super) fn snapshot(harness: &EditorFrameHarness) -> DisplaySnapshot {
    view(harness)
        .latest_display_snapshot
        .clone()
        .expect("a snapshot")
}

/// One frame with `events`.
pub(super) fn send(harness: &mut EditorFrameHarness, events: Vec<egui::Event>) {
    let _ = harness.frames.run_event_to_tessellation_frame(|frames| {
        let mut input = frames.timed_input(super::super::render::PROFILE_SCREEN_SIZE);
        input.events = events;
        input
    });
}

/// Frames with no input. egui smooths wheel deltas over many frames, so
/// settle well after a large wheel.
pub(super) fn settle(harness: &mut EditorFrameHarness, frames: usize) {
    for _ in 0..frames {
        send(harness, Vec::new());
    }
}

/// One wheel event over the centre of the editor.
pub(super) fn wheel(harness: &mut EditorFrameHarness, delta: egui::Vec2) {
    let pos = harness.editor_rect.center();
    send(
        harness,
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                source: egui::MouseWheelSource::Unknown,
                delta,
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::default(),
            },
        ],
    );
}
