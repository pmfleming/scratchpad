//! Driving the whole app (tile, scroll area, editor) with wheel, key and
//! pointer input, and reading back the canvas, the scroll offsets, the wrap
//! width and the caret, for the sideways-scrolling tests.
use super::super::render::profile_app;
use super::super::support::{install_profile_tab, unique_profile_session_root};
use super::{EditorFrameHarness, EditorFrameInteraction};
use crate::ScratchpadApp;
use crate::app::domain::{
    BufferState, CharCursor, CursorRange, CursorRevealMode, EditorViewState, WorkspaceTab,
};
use crate::app::ui::scrolling::{DisplayRow, DisplaySnapshot};
use eframe::egui;
use std::sync::Arc;

/// A harness over one tab holding `text`, after `configure` has set up the
/// app (settings such as word wrap and padding). With `markdown`, Markdown
/// is on and its fence index is complete before this returns.
pub(super) fn harness_with(
    text: &str,
    markdown: bool,
    configure: impl FnOnce(&mut ScratchpadApp),
) -> EditorFrameHarness {
    harness_with_tab(tab_with(text, markdown), markdown, configure)
}

/// A tab holding `text` in one view, with Markdown on or off.
pub(super) fn tab_with(text: &str, markdown: bool) -> WorkspaceTab {
    let mut buffer = BufferState::new("canvas.md".to_owned(), text.to_owned(), None);
    buffer.markdown = markdown;
    WorkspaceTab::new(buffer)
}

/// [`harness_with`] over a prepared tab (several views, for example).
pub(super) fn harness_with_tab(
    tab: WorkspaceTab,
    markdown: bool,
    configure: impl FnOnce(&mut ScratchpadApp),
) -> EditorFrameHarness {
    let session_root = unique_profile_session_root("editor-canvas");
    let mut app = profile_app(&session_root);
    configure(&mut app);
    install_profile_tab(&mut app, tab, |_| ());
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

/// The scroll state of a view after the last frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Canvas {
    /// Width of the scroll content (the gutter, the editor and padding).
    pub(super) width: f32,
    /// Width of the visible pane.
    pub(super) viewport: f32,
    /// Height of the visible pane (less a horizontal scrollbar).
    pub(super) height: f32,
    pub(super) x: f32,
    pub(super) y: f32,
}

impl Canvas {
    pub(super) fn of(view: &EditorViewState, buffer: &BufferState) -> Self {
        Self {
            width: view.scroll.extent().max_line_width,
            viewport: view.scroll.metrics().viewport_rect.width(),
            height: view.scroll.metrics().viewport_rect.height(),
            x: view.scroll.horizontal_px(),
            y: view.editor_pixel_offset_resolved(buffer).y,
        }
    }

    pub(super) fn is_pane_width(self) -> bool {
        (self.width - self.viewport).abs() < 0.5
    }
}

/// The active view's canvas.
pub(super) fn canvas(harness: &EditorFrameHarness) -> Canvas {
    Canvas::of(view(harness), buffer(harness))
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

pub(super) fn key(harness: &mut EditorFrameHarness, key: egui::Key, modifiers: egui::Modifiers) {
    send(
        harness,
        vec![egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        }],
    );
}

pub(super) fn type_text(harness: &mut EditorFrameHarness, text: &str) {
    send(harness, vec![egui::Event::Text(text.to_owned())]);
}

/// Puts the caret at document char `index` and asks for it to be revealed.
pub(super) fn place_caret(harness: &mut EditorFrameHarness, index: usize) {
    let tab = harness.app_mut().tab_manager.active_tab_mut().expect("tab");
    let view_id = tab.layout.active_view_id;
    let (buffer, view) = tab.buffer_and_view_mut(view_id).expect("view");
    let caret = CursorRange::one(CharCursor::new(index));
    view.set_cursor_range_anchored(buffer, caret);
    view.set_pending_cursor_range_anchored(buffer, caret);
    view.request_cursor_reveal(CursorRevealMode::KeepVisible);
}

pub(super) fn caret(harness: &EditorFrameHarness) -> usize {
    view(harness).cursor_range.expect("a caret").primary.index
}

/// The galley the active view drew last, and the document char it starts at.
pub(super) fn drawn_galley(harness: &EditorFrameHarness) -> (Arc<egui::Galley>, usize) {
    let view = view(harness);
    let base = view
        .latest_display_snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.row_char_range(DisplayRow(0)))
        .expect("snapshot")
        .start as usize;
    let galley = view.layout_cache.newest_at(base).expect("galley");
    (Arc::clone(galley), base)
}

/// Screen x of the caret: the editor's rect plus the caret's galley x.
pub(super) fn caret_screen_x(harness: &EditorFrameHarness) -> f32 {
    let id = crate::app::ui::editor_content::native_editor::editor_widget_id(view(harness).id);
    let rect = harness
        .frames
        .ctx()
        .read_response(id)
        .expect("a response")
        .rect;
    let (galley, base) = drawn_galley(harness);
    let local = egui::text::CCursor::new(caret(harness) - base);
    rect.left() + galley.pos_from_cursor(local).center().x
}

/// Panics unless the caret is inside the visible pane.
pub(super) fn assert_caret_visible(harness: &EditorFrameHarness, context: &str) {
    let x = caret_screen_x(harness);
    let pane = view(harness).scroll.metrics().viewport_rect;
    assert!(
        x >= pane.left() && x <= pane.right(),
        "{context}: caret at x {x:.1}, pane {:.1}..{:.1} ({:?})",
        pane.left(),
        pane.right(),
        canvas(harness)
    );
}

/// Char index of the first `needle` in the active document.
pub(super) fn char_index(harness: &EditorFrameHarness, needle: &str) -> usize {
    let text = buffer(harness).text();
    text[..text.find(needle).expect("needle")].chars().count()
}
