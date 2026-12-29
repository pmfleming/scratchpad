mod autoscroll;
#[cfg(test)]
mod awaited_text_tests;
mod chrome;
mod context_menu;
mod decisions;
#[cfg(test)]
mod reading_width_tests;
#[cfg(test)]
mod scroll_end_tests;
mod scroll_frame;
mod scroll_input;
mod still_view;
mod style;
#[cfg(test)]
mod two_pane_tests;
mod wide_canvas;
#[cfg(test)]
mod wrapped_table_tests;
#[cfg(test)]
mod zoom_tests;

use self::autoscroll::apply_selection_edge_autoscroll_intent;
use self::chrome::{apply_tile_body_focus, handle_tile_click, paint_tile_border, paint_tile_frame};
use self::decisions::{context_menu_attach_policy, scrollbar_visibility_for_drag_active};
use self::scroll_frame::{
    anchored_char, drain_pending_scroll_intents, editor_scroll_content_size, end_scroll_content,
    follow_text_moved, grown, height_to_text_end, publish_scroll_manager_metrics,
    recover_unresolved_piece_anchor, scroll_offset_before_layout, shift_by_lines_edited_above,
    sync_local_scroll_state, sync_programmatic_scroll_offset, virtual_editor_content_height,
};
use self::scroll_input::{
    local_scroll_source, resolve_editor_scroll_offset_override, scrollbar_policy_from_egui,
};
use self::still_view::{StillPlace, keep_room};
use self::style::{editor_content_style, editor_font_id};
use self::wide_canvas::WrappedCanvas;
use crate::app::app_state::{ScratchpadApp, workspace};
use crate::app::domain::markdown::DocumentFences;
use crate::app::domain::{
    BufferId, BufferState, EditorViewState, MarkdownStyle, PartedLayout, SplitPath, ViewId,
    WorkspaceTab,
};
use crate::app::ui::editor_content::extent::DrawnRows;
use crate::app::ui::editor_content::{
    self, EditorContentOutcome, EditorContentStyle, MarkdownLayout, StillView, editor_row_height,
};
use crate::app::ui::scrolling;
use crate::app::ui::scrolling::DisplaySnapshot;
use crate::app::ui::tab_drag;
use crate::app::ui::tile_header::{
    self, SplitPreviewOverlay, TileAction, TileHeaderRequest, TileHeaderState,
};
use crate::app::ui::widget_ids;
use eframe::egui;
use std::cell::RefCell;
use std::sync::Arc;

const EDITOR_SCROLLBAR_THICKNESS: f32 = 7.0;

struct TileBodyOutcome {
    changed: bool,
    focused: bool,
    interaction_response: Option<egui::Response>,
}

#[derive(Clone)]
pub(super) struct TileRenderRequest {
    pub(super) tab_index: usize,
    pub(super) view_id: ViewId,
    pub(super) pane_path: SplitPath,
    pub(super) rect: egui::Rect,
    pub(super) is_active: bool,
    pub(super) multiple_tiles_visible: bool,
}

pub(super) struct TileRenderState<'a> {
    pub(super) actions: &'a mut Vec<TileAction>,
    pub(super) any_editor_changed: &'a mut bool,
    pub(super) preview_overlay: &'a mut Option<SplitPreviewOverlay>,
}

struct TileScrollRequest<'a> {
    view_id: ViewId,
    pane_path: &'a SplitPath,
    scroll_bar_visibility: egui::scroll_area::ScrollBarVisibility,
    content_style: EditorContentStyle<'a>,
}

pub(super) fn render_tile(
    ui: &mut egui::Ui,
    app: &mut ScratchpadApp,
    request: TileRenderRequest,
    state: &mut TileRenderState<'_>,
) {
    widget_ids::rect_scope_with_layout(
        ui,
        request.rect,
        "tile.root",
        egui::Layout::top_down(egui::Align::Min),
        |ui| render_tile_contents(ui, app, request, state),
    );
}

fn render_tile_contents(
    ui: &mut egui::Ui,
    app: &mut ScratchpadApp,
    request: TileRenderRequest,
    state: &mut TileRenderState<'_>,
) {
    super::handle_editor_zoom(ui, request.rect, app, request.view_id);
    let tile_response = handle_tile_click(ui, app, &request, state.actions);
    paint_tile_frame(
        ui,
        request.rect,
        app.state.app_settings.editor_background_color(),
    );

    let body_outcome = render_tile_body(ui, app, &request);
    *state.any_editor_changed |= body_outcome.changed;
    apply_tile_body_focus(
        body_outcome.focused && !workspace::focus_moves_from_view(app, request.view_id),
        request.is_active,
        request.view_id,
        state.actions,
    );
    render_tile_header(ui, app, &request, state);
    paint_tile_border(
        ui,
        request.rect,
        request.is_active,
        request.multiple_tiles_visible,
        app.state.app_settings.platform_profile(),
    );
    if let Some(editor_response) = body_outcome.interaction_response.as_ref() {
        context_menu::attach_editor_context_menu(editor_response, ui, app, &request, state.actions);
    }
    if should_attach_tile_context_menu(&tile_response, body_outcome.interaction_response.as_ref()) {
        context_menu::attach_editor_context_menu(&tile_response, ui, app, &request, state.actions);
    }
}

fn should_attach_tile_context_menu(
    tile_response: &egui::Response,
    editor_response: Option<&egui::Response>,
) -> bool {
    let pointer_pos = tile_response
        .ctx
        .input(|input| input.pointer.interact_pos());
    context_menu_attach_policy(editor_response.map(|response| response.rect), pointer_pos)
}

fn render_tile_header(
    ui: &mut egui::Ui,
    app: &mut ScratchpadApp,
    request: &TileRenderRequest,
    state: &mut TileRenderState<'_>,
) {
    tile_header::render_tile_header(
        ui,
        app,
        TileHeaderRequest {
            tab_index: request.tab_index,
            view_id: request.view_id,
            pane_path: request.pane_path.clone(),
            tile_rect: request.rect,
            can_close: request.multiple_tiles_visible,
        },
        &mut TileHeaderState {
            actions: state.actions,
            preview_overlay: state.preview_overlay,
        },
    );
}

fn render_tile_body(
    ui: &mut egui::Ui,
    app: &mut ScratchpadApp,
    request: &TileRenderRequest,
) -> TileBodyOutcome {
    widget_ids::rect_scope_with_layout(
        ui,
        request.rect,
        "tile.body",
        egui::Layout::top_down(egui::Align::Min),
        |ui| render_tile_body_contents(ui, app, request),
    )
    .inner
}

fn render_tile_body_contents(
    ui: &mut egui::Ui,
    app: &mut ScratchpadApp,
    request: &TileRenderRequest,
) -> TileBodyOutcome {
    let request_focus = workspace::should_focus_view(app, request.view_id);
    let base_size = app.state.app_settings.font_size();
    let font_size = app.tab_manager.tabs.as_slice()[request.tab_index]
        .layout
        .view(request.view_id)
        .map_or(base_size, |view| view.effective_font_size(base_size));
    let editor_font_id = editor_font_id(font_size);
    let mut content_style =
        editor_content_style(app, request.is_active, request_focus, &editor_font_id);
    let (right_to_left, markdown_buffer) = app
        .tab_manager
        .tabs
        .as_slice()
        .get(request.tab_index)
        .and_then(|tab| tab.buffer_for_view(request.view_id))
        .map_or((false, None), |buffer| {
            (
                buffer.right_to_left_reading_order,
                buffer.markdown.then_some(buffer.id),
            )
        });
    content_style.text_edit.right_to_left_reading_order = right_to_left;
    let lent = markdown_buffer.and_then(|buffer_id| lend_markdown_fences(app, buffer_id));
    if let Some((_, fences)) = &lent {
        content_style.text_edit.markdown = Some(MarkdownLayout {
            style: MarkdownStyle::cached(
                content_style.text_edit.text_color,
                app.state.app_settings.editor_background_color(),
                app.state.app_settings.editor_heading_color(),
            ),
            fences,
        });
    }
    content_style.text_edit.line_changes = (app.state.app_settings.show_unsaved_changes())
        .then_some(&app.state.background_io.save_deltas);
    let tab = &mut app.tab_manager.tabs.as_mut_slice()[request.tab_index];
    let Some(_) = tab.buffer_for_view(request.view_id) else {
        return_markdown_fences(app, lent);
        return TileBodyOutcome {
            changed: false,
            focused: false,
            interaction_response: None,
        };
    };

    let previous_snapshot = take_previous_snapshot(ui, tab, request.view_id);
    let outcome = show_editor_scroll_area(
        ui,
        tab,
        TileScrollRequest {
            view_id: request.view_id,
            pane_path: &request.pane_path,
            scroll_bar_visibility: editor_scroll_bar_visibility(ui.ctx()),
            content_style: EditorContentStyle {
                previous_snapshot: previous_snapshot.as_ref(),
                ..content_style
            },
        },
    );
    restore_previous_snapshot_if_needed(tab, request.view_id, previous_snapshot);
    return_markdown_fences(app, lent);
    if request_focus {
        workspace::consume_focus_request(app, request.view_id);
    }

    TileBodyOutcome {
        changed: outcome.changed,
        focused: outcome.focused,
        interaction_response: outcome.interaction_response,
    }
}

/// A document's fences, lent to one editor frame (see `MarkdownLayout`).
type LentFences = (BufferId, RefCell<DocumentFences>);

/// Starts the document's fence index if it has none, and lends it to this
/// frame's editor. Called only for a document with Markdown on.
fn lend_markdown_fences(app: &mut ScratchpadApp, buffer_id: BufferId) -> Option<LentFences> {
    app.ensure_markdown_fence_index(buffer_id);
    let fences = app.state.background_io.markdown_fences.take(buffer_id)?;
    Some((buffer_id, RefCell::new(fences)))
}

/// Gives lent fences back, resuming the scan if the frame's edits moved the
/// frontier back.
fn return_markdown_fences(app: &mut ScratchpadApp, lent: Option<LentFences>) {
    let Some((buffer_id, fences)) = lent else {
        return;
    };
    let mut fences = fences.into_inner();
    let needs_scan = fences.index().needs_scan();
    if fences.take_views_changed() {
        app.tab_manager.mark_session_dirty();
    }
    app.state
        .background_io
        .markdown_fences
        .put_back(buffer_id, fences);
    if needs_scan {
        app.resume_markdown_fence_scan(buffer_id);
    }
}

fn editor_scroll_bar_visibility(ctx: &egui::Context) -> egui::scroll_area::ScrollBarVisibility {
    scrollbar_visibility_for_drag_active(tab_drag::is_drag_active_for_context(ctx))
}

/// The rows the view showed last. Those of text that was edited since only
/// say how far the edit moved the view.
fn take_previous_snapshot(
    ui: &egui::Ui,
    tab: &mut WorkspaceTab,
    view_id: ViewId,
) -> Option<DisplaySnapshot> {
    let (buffer, view) = tab.buffer_and_view_mut(view_id)?;
    let snapshot = view.latest_display_snapshot.take();
    let current = Some(buffer.document_revision());
    if view.latest_display_snapshot_revision == current {
        return snapshot;
    }
    view.latest_display_snapshot_revision = None;
    if let Some(drawn) = snapshot {
        let scroll_id = editor_scroll_id(view_id);
        shift_by_lines_edited_above(ui, view, buffer, scroll_id, &drawn);
    }
    None
}

fn editor_scroll_id(view_id: ViewId) -> egui::Id {
    widget_ids::root_id(("editor_scroll", view_id))
}

fn show_editor_scroll_area(
    ui: &mut egui::Ui,
    tab: &mut WorkspaceTab,
    request: TileScrollRequest<'_>,
) -> EditorContentOutcome {
    let frame = prepare_editor_scroll_frame(ui, tab, request.view_id, &request.content_style);
    let previous_snapshot = frame.previous_snapshot;
    let word_wrap = request.content_style.text_edit.word_wrap;
    let padding = editor_content::vertical_padding(request.content_style.editor_gutter);
    let canvas = frame.canvas;
    let scrollbar_x = if word_wrap && !canvas.scrolls_sideways {
        scrolling::ScrollbarPolicy::Hidden
    } else {
        scrollbar_policy_from_egui(request.scroll_bar_visibility)
    };
    let tall = tab.layout.view(request.view_id).and_then(tall_tables);
    let drawn = request.content_style.previous_snapshot;
    let tall = tall.as_deref().zip(drawn).map(drawn_rows);
    let travel = |top, distance| tall.map_or(top + distance, |rows| rows.travel(top, distance));
    let output = scrolling::ScrollArea::new(frame.scroll_id)
        .travel(tall.is_some().then_some(&travel))
        .interaction_id(widget_ids::root_id((
            "editor_scroll.interaction",
            request.pane_path,
        )))
        .source(local_scroll_source(request.scroll_bar_visibility))
        .scrollbar_x(scrollbar_x)
        .scrollbar_y(scrollbar_policy_from_egui(request.scroll_bar_visibility))
        .reserve_vertical_gutter(word_wrap)
        .min_content_size(egui::vec2(canvas.kept_width, frame.virtual_content_height))
        // Match the no-overscroll clamp applied in `resolve_editor_scroll_offset_override`.
        // Otherwise the scrollbar's track is sized for one extra viewport-height of
        // overscroll while the offset is clamped to `content - viewport`, so the thumb
        // pins at ~93% of the track and the per-frame clamp tug-of-war flickers.
        .eof_overscroll(false)
        .show_viewport(ui, |ui, _offset, viewport| {
            let gutter_snapshot = request.content_style.previous_snapshot;
            let mut content_style = request.content_style;
            content_style.viewport = Some(viewport);
            content_style.gutter_snapshot = gutter_snapshot;
            content_style.previous_snapshot = previous_snapshot;
            content_style.text_edit.still = Some(frame.still);
            tab.buffer_and_view_mut(request.view_id).map_or_else(
                missing_editor_content_outcome,
                |(buffer, view)| {
                    editor_content::render_editor_content(ui, buffer, view, content_style)
                },
            )
        });

    let mut content_size = editor_scroll_content_size(
        output.content_size,
        frame.virtual_content_height,
        word_wrap.then(|| canvas.width_for(&output)),
    );
    if let Some((buffer, view)) = tab.buffer_and_view_mut(request.view_id) {
        let top = output.state.offset.y;
        let visible = egui::Rangef::new(top, top + output.inner_rect.height());
        content_size.y =
            height_to_text_end(view, buffer, content_size.y, visible, padding, &frame.still);
    }
    if selection_drag_active(
        ui,
        output.inner.interaction_response.as_ref(),
        output.inner_rect,
    ) {
        suppress_selection_drag_reveals(tab, request.view_id);
    }
    finish_editor_scroll_frame(ui, tab, request.view_id, &frame, &output, content_size);
    apply_selection_edge_autoscroll_intent(
        ui,
        tab,
        request.view_id,
        frame.scroll_id,
        output.inner.interaction_response.as_ref(),
        output.inner_rect,
        frame.row_height,
    );
    output.inner
}

/// The tables a view showed last, when some lines of them have several rows.
fn tall_tables(view: &EditorViewState) -> Option<Arc<PartedLayout>> {
    let (_, parts) = view.drawn_grids.as_ref()?;
    parts.has_tall_lines().then(|| Arc::clone(parts))
}

fn drawn_rows<'a>((parts, drawn): (&'a PartedLayout, &DisplaySnapshot)) -> DrawnRows<'a> {
    DrawnRows {
        parts,
        first_row: drawn.first_document_row(),
        row_height: drawn.row_height(),
    }
}

struct EditorScrollFrame<'a> {
    scroll_id: egui::Id,
    previous_snapshot: Option<&'a DisplaySnapshot>,
    layout_requested_scroll_offset: Option<egui::Vec2>,
    row_height: f32,
    font_size: f32,
    virtual_content_height: f32,
    canvas: WrappedCanvas,
    still: StillView,
}

fn prepare_editor_scroll_frame<'a>(
    ui: &egui::Ui,
    tab: &mut WorkspaceTab,
    view_id: ViewId,
    content_style: &EditorContentStyle<'a>,
) -> EditorScrollFrame<'a> {
    let scroll_id = editor_scroll_id(view_id);
    let previous_snapshot =
        previous_snapshot_for_current_layout(ui, tab, view_id, scroll_id, content_style);
    recover_unresolved_piece_anchor(ui, tab, view_id, scroll_id, previous_snapshot);
    if let Some((buffer, view)) = tab.buffer_and_view_mut(view_id) {
        drain_pending_scroll_intents(view, buffer, previous_snapshot, None);
    }
    let layout_requested_scroll_offset =
        layout_resize_scroll_offset(ui, tab, view_id, scroll_id, content_style);
    let scroll_offset = layout_requested_scroll_offset.unwrap_or_else(|| {
        scroll_offset_before_layout(ui, tab, view_id, scroll_id, previous_snapshot)
    });
    let row_height = editor_row_height(ui, content_style.text_edit.editor_font_id);
    let viewport_height = ui.available_rect_before_wrap().height().max(0.0);
    let font_size = content_style.text_edit.editor_font_id.size;
    let (still, zoomed) = tab
        .buffer_for_view(view_id)
        .zip(tab.layout.view(view_id))
        .map_or(
            (StillView::natural(scroll_offset.y), false),
            |(buffer, view)| {
                let place = StillPlace {
                    drawn: previous_snapshot,
                    grown: grown(view, font_size),
                    anchor: anchored_char(view, buffer),
                    row_height,
                    viewport_height,
                    line_count: buffer.line_count(),
                };
                (place.find(scroll_offset.y), place.zoomed())
            },
        );
    // Rows of text at another size say nothing about how it wraps now.
    let previous_snapshot = previous_snapshot.filter(|_| !zoomed);
    keep_room(ui, scroll_id, still.y);
    let edit = &content_style.text_edit;
    let canvas = WrappedCanvas::for_tile(tab, view_id, edit.word_wrap, edit.markdown.is_some());
    let scroll_offset = if canvas.word_wrap && !canvas.scrolls_sideways {
        egui::vec2(0.0, still.y)
    } else {
        egui::vec2(scroll_offset.x, still.y)
    };
    sync_local_scroll_state(ui, scroll_id, scroll_offset);
    let virtual_content_height = virtual_editor_content_height(
        tab,
        view_id,
        row_height.max(content_style.text_edit.editor_font_id.size),
        viewport_height,
        previous_snapshot,
    );
    // Nor how far the text goes: that is known once it is laid out.
    let least_height = if zoomed {
        still.y + viewport_height
    } else {
        0.0
    };
    EditorScrollFrame {
        scroll_id,
        previous_snapshot,
        layout_requested_scroll_offset,
        row_height,
        font_size,
        virtual_content_height: virtual_content_height.max(least_height),
        canvas,
        still,
    }
}

fn layout_resize_scroll_offset(
    ui: &egui::Ui,
    tab: &WorkspaceTab,
    view_id: ViewId,
    scroll_id: egui::Id,
    content_style: &EditorContentStyle<'_>,
) -> Option<egui::Vec2> {
    if !wrapped_viewport_width_changed(
        rows_wrap(tab, view_id, content_style),
        previous_wrapped_viewport_width(tab, view_id)?,
        current_wrapped_viewport_width(ui, scroll_id)?,
    ) {
        return None;
    }

    Some(scrolling::ScrollState::load(ui, scroll_id).offset)
}

fn previous_snapshot_for_current_layout<'a>(
    ui: &egui::Ui,
    tab: &WorkspaceTab,
    view_id: ViewId,
    scroll_id: egui::Id,
    content_style: &EditorContentStyle<'a>,
) -> Option<&'a DisplaySnapshot> {
    let previous_snapshot = content_style.previous_snapshot?;
    let Some(previous_width) = previous_wrapped_viewport_width(tab, view_id) else {
        return Some(previous_snapshot);
    };
    let Some(current_width) = current_wrapped_viewport_width(ui, scroll_id) else {
        return Some(previous_snapshot);
    };

    (!wrapped_viewport_width_changed(
        rows_wrap(tab, view_id, content_style),
        previous_width,
        current_width,
    ))
    .then_some(previous_snapshot)
}

/// Whether the rows shown last depend on the view's width.
fn rows_wrap(tab: &WorkspaceTab, view_id: ViewId, content_style: &EditorContentStyle<'_>) -> bool {
    let tall = || tab.layout.view(view_id).and_then(tall_tables).is_some();
    content_style.text_edit.word_wrap || tall()
}

fn previous_wrapped_viewport_width(tab: &WorkspaceTab, view_id: ViewId) -> Option<f32> {
    tab.layout
        .view(view_id)
        .map(|view| view.scroll.metrics().viewport_rect.width())
        .filter(|width| width.is_finite() && *width > 0.0)
}

fn current_wrapped_viewport_width(ui: &egui::Ui, scroll_id: egui::Id) -> Option<f32> {
    let outer_rect = ui.available_rect_before_wrap();
    let width = outer_rect.width() - current_vertical_scrollbar_width(ui, scroll_id, outer_rect);
    (width.is_finite() && width > 0.0).then_some(width)
}

fn current_vertical_scrollbar_width(
    ui: &egui::Ui,
    scroll_id: egui::Id,
    outer_rect: egui::Rect,
) -> f32 {
    let state = scrolling::ScrollState::load(ui, scroll_id);
    let viewport_height = state.viewport_size.y.max(outer_rect.height());
    if state.content_size.y > viewport_height + 0.5 {
        EDITOR_SCROLLBAR_THICKNESS
    } else {
        0.0
    }
}

fn wrapped_viewport_width_changed(
    word_wrap: bool,
    previous_width: f32,
    current_width: f32,
) -> bool {
    word_wrap && (previous_width - current_width).abs() >= 1.0
}

fn finish_editor_scroll_frame(
    ui: &egui::Ui,
    tab: &mut WorkspaceTab,
    view_id: ViewId,
    frame: &EditorScrollFrame<'_>,
    output: &scrolling::ScrollAreaOutput<EditorContentOutcome>,
    content_size: egui::Vec2,
) {
    if let Some((buffer, view)) = tab.buffer_and_view_mut(view_id) {
        let pane = output.inner_rect.width();
        wide_canvas::record(view, frame.canvas, content_size.x, pane);
        let metrics = scrolling::ViewportMetrics {
            viewport_rect: output.inner_rect,
            row_height: frame.row_height,
        };
        publish_scroll_manager_metrics(view, metrics, content_size);
        view.drawn_font_size = frame.font_size;
        let past_end = end_scroll_content(ui, frame.scroll_id, output.state, content_size.y);
        let had_pending_intents = !view.pending_intents.is_empty();
        if output.did_scroll {
            view.clear_cursor_reveal();
        }
        drain_pending_scroll_intents(
            view,
            buffer,
            frame.previous_snapshot,
            Some(output.state.offset),
        );
        if had_pending_intents {
            sync_programmatic_scroll_offset(ui, view, buffer, frame.scroll_id, output.inner_rect);
        } else {
            settle_scroll_offset(ui, view, buffer, frame, output, past_end);
        }
        view.upgrade_scroll_anchor_to_piece(buffer);
    }
}

/// Where the frame leaves a view that no caret or command moved: where the
/// wheel, the scrollbar or a resize put it, but not past the text's end.
fn settle_scroll_offset(
    ui: &egui::Ui,
    view: &mut EditorViewState,
    buffer: &mut BufferState,
    frame: &EditorScrollFrame<'_>,
    output: &scrolling::ScrollAreaOutput<EditorContentOutcome>,
    past_end: bool,
) {
    let extent = view.scroll.extent();
    // A held scrollbar says where the view is. Following the text it was over
    // instead, which other rows laid out above can move, would take the view
    // off the pointer and back in turns.
    let placed = output.did_scroll || output.scrollbar_held || past_end;
    let moved_to = placed.then_some(output.state.offset);
    if let Some(offset) = resolve_editor_scroll_offset_override(
        egui::vec2(extent.max_line_width, extent.height),
        output.inner_rect.size(),
        frame.layout_requested_scroll_offset,
        None,
        moved_to,
    ) {
        view.set_editor_pixel_offset_resolved(buffer, offset);
    } else if frame.previous_snapshot.is_none() {
        let height = output.inner_rect.height();
        follow_text_moved(
            ui,
            view,
            buffer,
            frame.scroll_id,
            output.state.offset,
            height,
        );
    }
}

fn selection_drag_active(
    ui: &egui::Ui,
    interaction_response: Option<&egui::Response>,
    inner_rect: egui::Rect,
) -> bool {
    let primary_down = ui.input(|input| input.pointer.button_down(egui::PointerButton::Primary));
    let pointer_near_editor = ui
        .input(|input| input.pointer.latest_pos())
        .is_some_and(|pos| inner_rect.expand(32.0).contains(pos));
    primary_down
        && pointer_near_editor
        && interaction_response
            .is_some_and(|response| response.dragged_by(egui::PointerButton::Primary))
        && !interaction_response
            .is_some_and(|response| editor_content::holds_column(ui.ctx(), response.id))
}

fn suppress_selection_drag_reveals(tab: &mut WorkspaceTab, view_id: ViewId) {
    if let Some(view) = tab.layout.view_mut(view_id) {
        suppress_view_reveals_for_selection_drag(view);
    }
}

fn suppress_view_reveals_for_selection_drag(view: &mut EditorViewState) {
    view.clear_cursor_reveal();
    view.pending_intents
        .retain(|intent| !matches!(intent, scrolling::ScrollIntent::Reveal { .. }));
}

fn restore_previous_snapshot_if_needed(
    tab: &mut WorkspaceTab,
    view_id: ViewId,
    previous_snapshot: Option<DisplaySnapshot>,
) {
    if tab
        .layout
        .view(view_id)
        .is_some_and(|view| view.latest_display_snapshot.is_none())
        && let Some(view) = tab.layout.view_mut(view_id)
    {
        view.latest_display_snapshot = previous_snapshot;
    }
}

fn missing_editor_content_outcome() -> EditorContentOutcome {
    EditorContentOutcome {
        changed: false,
        focused: false,
        interaction_response: None,
        wider_than_pane: false,
    }
}

#[cfg(test)]
mod tests {
    use super::wrapped_viewport_width_changed;

    #[test]
    fn wrapped_width_change_is_only_significant_for_word_wrap() {
        assert!(wrapped_viewport_width_changed(true, 640.0, 520.0));
        assert!(!wrapped_viewport_width_changed(false, 640.0, 520.0));
        assert!(!wrapped_viewport_width_changed(true, 640.0, 639.5));
    }
}
