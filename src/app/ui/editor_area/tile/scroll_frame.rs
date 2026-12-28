use super::still_view::StillPlace;
use crate::app::domain::{BufferState, EditorViewState, ViewId, WorkspaceTab};
use crate::app::ui::editor_content::{StillRows, StillView, extent};
use crate::app::ui::scrolling;
use crate::app::ui::scrolling::{DisplaySnapshot, ScrollAnchor};
use eframe::egui;

pub(super) fn recover_unresolved_piece_anchor(
    ui: &egui::Ui,
    tab: &mut WorkspaceTab,
    view_id: ViewId,
    scroll_id: egui::Id,
    snapshot_fallback: Option<&DisplaySnapshot>,
) {
    let preserved_offset = scrolling::ScrollState::load(ui, scroll_id).offset;
    let Some((buffer, view)) = tab.buffer_and_view_mut(view_id) else {
        return;
    };
    let ScrollAnchor::Piece { anchor, .. } = view.scroll.anchor() else {
        return;
    };
    let snapshot = view.latest_display_snapshot.as_ref().or(snapshot_fallback);
    let resolved_char_offset = buffer.document().piece_tree().anchor_position(anchor);
    let unresolved = match resolved_char_offset {
        Some(char_offset) => snapshot
            .is_some_and(|snapshot| snapshot.row_for_char_offset(char_offset as u32).is_none()),
        None => true,
    };
    if !unresolved {
        return;
    }

    if !release_tracked_piece_anchor(view, buffer) {
        view.scroll.replace_anchor(ScrollAnchor::TOP);
    }
    view.set_editor_pixel_offset(preserved_offset);
}

pub(super) fn sync_local_scroll_state(ui: &egui::Ui, scroll_id: egui::Id, offset: egui::Vec2) {
    let mut local_state = scrolling::ScrollState::load(ui, scroll_id);
    local_state.offset = offset;
    local_state.store(ui, scroll_id);
}

pub(super) fn virtual_editor_content_height(
    tab: &WorkspaceTab,
    view_id: ViewId,
    virtual_row_height: f32,
    viewport_height: f32,
    previous_snapshot: Option<&DisplaySnapshot>,
) -> f32 {
    tab.buffer_for_view(view_id).map_or_default(|buffer| {
        extent::scroll_content_height(
            buffer.line_count().max(1),
            virtual_row_height,
            viewport_height,
            previous_snapshot,
        )
    })
}

pub(super) fn publish_scroll_manager_metrics(
    view: &mut EditorViewState,
    metrics: scrolling::ViewportMetrics,
    content_size: egui::Vec2,
) {
    view.scroll.set_metrics(metrics);
    view.scroll.set_extent(scrolling::ContentExtent {
        height: content_size.y,
        max_line_width: content_size.x,
    });
}

/// The offset a view is laid out at. A text anchor needs the rows of the
/// text it is in; when the text changed since the view was drawn (typing in
/// another pane of the file), they are not known yet, and the view stays
/// where it was drawn last, moved by `shift_by_lines_edited_above`.
pub(super) fn scroll_offset_before_layout(
    ui: &egui::Ui,
    tab: &WorkspaceTab,
    view_id: ViewId,
    scroll_id: egui::Id,
    previous_snapshot: Option<&DisplaySnapshot>,
) -> egui::Vec2 {
    let (Some(view), Some(buffer)) = (tab.layout.view(view_id), tab.buffer_for_view(view_id))
    else {
        return egui::Vec2::ZERO;
    };
    let rows_known = view.latest_display_snapshot.is_some() || previous_snapshot.is_some();
    if !rows_known && view.scroll.anchor().piece_anchor().is_some() {
        return scrolling::ScrollState::load(ui, scroll_id).offset;
    }
    editor_pixel_offset_resolved(view, buffer, previous_snapshot)
}

/// Moves a view whose text changed since it was drawn by the lines that came
/// or went above it. It is then laid out from the same line of the text as
/// before, so its rows come out the same. `drawn` is what it showed.
pub(super) fn shift_by_lines_edited_above(
    ui: &egui::Ui,
    view: &EditorViewState,
    buffer: &BufferState,
    scroll_id: egui::Id,
    drawn: &DisplaySnapshot,
) {
    let mut state = scrolling::ScrollState::load(ui, scroll_id);
    // The anchor is at the start of the top row; the offset may have been
    // rounded to just above it.
    let top = state.offset.y / drawn.row_height() + 0.01;
    let line_drawn = drawn
        .row_for_document_row(top)
        .and_then(|row| drawn.logical_line_for(row));
    let line_now = anchored_line(view, buffer);
    if let (Some(line_drawn), Some(line_now)) = (line_drawn, line_now) {
        let moved = (line_now as f32 - line_drawn as f32) * drawn.row_height();
        state.offset.y = (state.offset.y + moved).max(0.0);
        // Or the offset is held back by the height of the text before.
        state.content_size.y = (state.content_size.y + moved).max(0.0);
        state.store(ui, scroll_id);
    }
}

fn anchored_line(view: &EditorViewState, buffer: &BufferState) -> Option<usize> {
    let offset = anchored_char(view, buffer)?;
    buffer.document().piece_tree().shown_line_index(offset)
}

/// After the layout of changed or zoomed text: when a line near the view now
/// wraps into more or fewer rows, the anchored text is not at the offset it was
/// `laid_out_at`. The frame is then laid out again before it is shown.
pub(super) fn follow_text_moved(
    ui: &egui::Ui,
    view: &EditorViewState,
    buffer: &BufferState,
    scroll_id: egui::Id,
    laid_out_at: egui::Vec2,
    viewport_height: f32,
) {
    let Some(y) = anchored_text_offset(view, buffer) else {
        return;
    };
    let place = StillPlace {
        drawn: view.latest_display_snapshot.as_ref(),
        grown: 1.0,
        anchor: anchored_char(view, buffer),
        row_height: view.scroll.metrics().row_height,
        viewport_height,
        line_count: buffer.line_count(),
    };
    let moved = (y - laid_out_at.y).abs() >= 0.5;
    if moved {
        sync_local_scroll_state(ui, scroll_id, egui::vec2(laid_out_at.x, y));
        ui.ctx()
            .request_discard("text above the view changed height");
    }
    // Passes run out when several panes ask.
    if moved || !place.is_settled(y) {
        ui.ctx().request_repaint();
    }
}

/// How much larger text of size `font_size` is than what `view` shows.
pub(super) fn grown(view: &EditorViewState, font_size: f32) -> f32 {
    let drawn = view.drawn_font_size;
    if drawn > 0.0 { font_size / drawn } else { 1.0 }
}

/// The char of the text the view is anchored to.
pub(super) fn anchored_char(view: &EditorViewState, buffer: &BufferState) -> Option<usize> {
    let anchor = view.scroll.anchor().piece_anchor()?;
    buffer.document().piece_tree().anchor_position(anchor)
}

/// Content y of the view's anchored text, if it was laid out.
fn anchored_text_offset(view: &EditorViewState, buffer: &BufferState) -> Option<f32> {
    let snapshot = view.latest_display_snapshot.as_ref()?;
    let offset = anchored_char(view, buffer)?;
    snapshot.row_for_char_offset(offset as u32)?;
    Some(view.editor_pixel_offset_resolved(buffer).y)
}

pub(super) fn drain_pending_scroll_intents(
    view: &mut EditorViewState,
    buffer: &mut BufferState,
    snapshot_fallback: Option<&DisplaySnapshot>,
    fallback_pixel_offset: Option<egui::Vec2>,
) {
    if view.pending_intents.is_empty() {
        return;
    }
    if pending_intents_include_reveal(view)
        && let Some(offset) = fallback_pixel_offset
        && current_scroll_anchor_unresolved(view, buffer, snapshot_fallback)
    {
        release_piece_anchor_and_restore_pixel_offset(view, buffer, offset);
    }
    let intents = std::mem::take(&mut view.pending_intents);
    let snapshot = view
        .latest_display_snapshot
        .as_ref()
        .or(snapshot_fallback)
        .cloned();
    let resolve = |id| buffer.document().piece_tree().anchor_position(id);
    let anchor_to_row = scrolling::display_aware_anchor_to_row(snapshot.as_ref(), resolve);
    for intent in intents {
        view.scroll
            .apply_intent(intent, &anchor_to_row, scrolling::naive_row_to_anchor);
    }
}

pub(super) fn sync_programmatic_scroll_offset(
    ui: &egui::Ui,
    view: &mut EditorViewState,
    buffer: &mut BufferState,
    scroll_id: egui::Id,
    viewport_rect: egui::Rect,
) {
    let content_size = egui::vec2(
        view.scroll.extent().max_line_width,
        view.scroll.extent().height,
    );
    let offset = super::scroll_input::resolve_editor_scroll_offset_override(
        content_size,
        viewport_rect.size(),
        Some(view.editor_pixel_offset_resolved(buffer)),
        None,
        None,
    )
    .unwrap_or_default();
    view.set_editor_pixel_offset_resolved(buffer, offset);
    sync_local_scroll_state(ui, scroll_id, offset);
    ui.ctx().request_repaint();
}

pub(super) fn editor_scroll_content_size(
    content_size: egui::Vec2,
    virtual_content_height: f32,
    wrapped_viewport_width: Option<f32>,
) -> egui::Vec2 {
    egui::vec2(
        wrapped_viewport_width
            .filter(|width| width.is_finite() && *width > 0.0)
            .unwrap_or(content_size.x),
        content_size.y.max(virtual_content_height.max(0.0)),
    )
}

/// The height of the scroll content, which ends at the text's end once the
/// view is at the last lines. Farther up it is the tallest measured so far:
/// a slice of long wrapped lines ends lower than the slices after it do.
/// The rows drawn count even where the editor was measured before the input
/// that moved the caret to them (Ctrl+End).
pub(super) fn height_to_text_end(
    view: &EditorViewState,
    buffer: &BufferState,
    content_height: f32,
    visible: egui::Rangef,
    padding: f32,
    still: &StillView,
) -> f32 {
    let Some(snapshot) = view.latest_display_snapshot.as_ref() else {
        return content_height;
    };
    let line_count = buffer.line_count().max(1);
    let row_height = snapshot.row_height();
    let text_height =
        extent::scroll_content_height(line_count, row_height, visible.span(), Some(snapshot));
    if snapshot.end_offset().is_some() {
        return text_height + padding;
    }
    let last_line_shown = snapshot.reaches_line(line_count - 1) && !waits_for_table(view);
    if matches!(still.rows, StillRows::Under { .. }) {
        // Its rows are not where their lines put them.
        let end = snapshot.content_height() + extent::EOF_TAIL_ROWS * row_height + padding;
        return if last_line_shown {
            end.max(visible.span())
        } else {
            content_height.max(end)
        };
    }
    // A table still to be laid out: the text goes as far as it did.
    let content_height = if waits_for_table(view) {
        content_height.max(view.scroll.extent().height)
    } else {
        content_height
    };
    let at_last_lines = visible.max >= line_count as f32 * row_height;
    if at_last_lines && last_line_shown {
        text_height + padding
    } else {
        content_height.max(text_height + padding)
    }
}

/// Whether a table that may have lines of several rows is not laid out yet.
fn waits_for_table(view: &EditorViewState) -> bool {
    view.drawn_grids
        .as_ref()
        .is_some_and(|(_, parts)| parts.may_grow)
}

/// Ends the scroll content at `height`. Returns whether the view was drawn
/// past that; it is then drawn again before it is shown.
pub(super) fn end_scroll_content(
    ui: &egui::Ui,
    scroll_id: egui::Id,
    drawn: scrolling::ScrollState,
    height: f32,
) -> bool {
    if height == drawn.content_size.y {
        return false;
    }
    let mut state = drawn;
    state.content_size.y = height;
    state.store(ui, scroll_id);
    let past_end = drawn.offset.y > (height - drawn.viewport_size.y).max(0.0) + 0.5;
    if past_end {
        ui.ctx()
            .request_discard("the view is past the end of the text");
        // Passes run out when several panes ask.
        ui.ctx().request_repaint();
    }
    past_end
}

fn editor_pixel_offset_resolved(
    view: &EditorViewState,
    buffer: &BufferState,
    snapshot_fallback: Option<&DisplaySnapshot>,
) -> egui::Vec2 {
    let snapshot = view.latest_display_snapshot.as_ref().or(snapshot_fallback);
    let resolve = |id| buffer.document().piece_tree().anchor_position(id);
    let anchor_to_row = scrolling::display_aware_anchor_to_row(snapshot, resolve);
    let y = view.scroll.pixel_offset_y(anchor_to_row);
    egui::vec2(view.scroll.horizontal_px(), y)
}

fn pending_intents_include_reveal(view: &EditorViewState) -> bool {
    view.pending_intents
        .iter()
        .any(|intent| matches!(intent, scrolling::ScrollIntent::Reveal { .. }))
}

fn current_scroll_anchor_unresolved(
    view: &EditorViewState,
    buffer: &BufferState,
    snapshot_fallback: Option<&DisplaySnapshot>,
) -> bool {
    let Some(anchor) = view.scroll.anchor().piece_anchor() else {
        return false;
    };
    let Some(snapshot) = view.latest_display_snapshot.as_ref().or(snapshot_fallback) else {
        return false;
    };
    let Some(char_offset) = buffer.document().piece_tree().anchor_position(anchor) else {
        return true;
    };
    snapshot.row_for_char_offset(char_offset as u32).is_none()
}

fn release_piece_anchor_and_restore_pixel_offset(
    view: &mut EditorViewState,
    buffer: &mut BufferState,
    offset: egui::Vec2,
) {
    view.set_editor_pixel_offset(offset);
    release_tracked_piece_anchor(view, buffer);
}

fn release_tracked_piece_anchor(view: &mut EditorViewState, buffer: &mut BufferState) -> bool {
    let Some(anchor) = view.take_piece_anchor_for_release() else {
        return false;
    };
    buffer
        .document_mut()
        .piece_tree_mut()
        .release_anchor(anchor);
    true
}

#[cfg(test)]
mod tests {
    use super::editor_scroll_content_size;
    use crate::app::domain::{BufferState, WorkspaceTab};
    use eframe::egui;

    #[test]
    fn wrapped_scroll_content_width_tracks_viewport() {
        let size = editor_scroll_content_size(egui::vec2(900.0, 200.0), 300.0, Some(640.0));

        assert_eq!(size, egui::vec2(640.0, 300.0));
    }

    #[test]
    fn unwrapped_scroll_content_width_preserves_measured_extent() {
        let size = editor_scroll_content_size(egui::vec2(900.0, 200.0), 300.0, None);

        assert_eq!(size, egui::vec2(900.0, 300.0));
    }

    #[test]
    fn virtual_content_height_has_only_the_tail_below_the_lines() {
        let text = (0..20)
            .map(|index| format!("line {index}"))
            .collect::<Vec<_>>()
            .join("\n");
        let tab = WorkspaceTab::new(BufferState::new("sample.txt".to_owned(), text, None));

        let height = super::virtual_editor_content_height(
            &tab,
            tab.layout.active_view_id,
            20.0,
            200.0,
            None,
        );

        assert_eq!(height, 460.0);
    }
}
