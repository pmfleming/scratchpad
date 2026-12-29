mod anchors;
mod caret_animation;
mod fonts_epoch;
mod layout_cache;
mod line_number_galleys;
mod markdown_style;
mod paragraph_galleys;
mod parted_layout;
mod search;
mod wrapped_rows;

use self::anchors::{
    AnchoredCursorRange, AnchoredSearchRange, release_anchors, resolve_cursor_anchor_range,
    sync_optional_cursor_anchor_range, take_cursor_anchors, take_search_anchors,
};
pub(crate) use caret_animation::CaretAnimationState;
pub(crate) use fonts_epoch::FontsEpoch;
pub(crate) use layout_cache::CodeBandRows;
pub use layout_cache::{LayoutCache, LayoutCacheKey, MarkdownLayoutKey};
pub(crate) use line_number_galleys::LineNumberGalleys;
pub(crate) use markdown_style::MarkdownStyle;
pub(crate) use paragraph_galleys::{ParagraphGalleys, word_ends};
pub use parted_layout::{PartedLayout, TableGeometry};
pub(crate) use wrapped_rows::{TallLine, WrappedRows};

use crate::app::domain::BufferId;
use crate::app::domain::CursorRange;
use crate::app::domain::buffer::{AnchorBias, AnchorId, AnchorOwner};
use crate::app::ui::scrolling::{DisplaySnapshot, ScrollAnchor, ScrollIntent, ScrollManager};
use eframe::egui;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_VIEW_ID: AtomicU64 = AtomicU64::new(1);

pub type ViewId = u64;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct SearchHighlightState {
    pub(crate) ranges: Vec<Range<usize>>,
    pub(crate) active_range_index: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchReplacementPreview {
    entries: std::sync::Arc<[SearchReplacementPreviewEntry]>,
    signature: u64,
}

impl SearchReplacementPreview {
    #[must_use]
    pub(crate) fn new(mut entries: Vec<SearchReplacementPreviewEntry>) -> Self {
        use std::hash::{Hash, Hasher};
        entries.sort_by_key(|entry| entry.range.start);
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        entries.hash(&mut hash);
        Self {
            entries: entries.into(),
            signature: hash.finish(),
        }
    }

    #[must_use]
    pub(crate) fn entries(&self) -> &[SearchReplacementPreviewEntry] {
        &self.entries
    }
    #[must_use]
    pub(crate) fn signature(&self) -> u64 {
        self.signature
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SearchReplacementPreviewEntry {
    pub(crate) range: Range<usize>,
    pub(crate) replacement: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct PublishedImeOutput {
    rect: egui::Rect,
    cursor_rect: egui::Rect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImePreeditState {
    pub(crate) text: String,
    pub(crate) active_range_chars: Option<Range<usize>>,
}

impl ImePreeditState {
    #[must_use]
    pub(crate) fn new(text: String, active_range_chars: Option<Range<usize>>) -> Self {
        Self {
            text,
            active_range_chars,
        }
    }
}

/// Cursor reveal preference. The actual scroll target rect is resolved by the
/// renderer once cursor geometry is known; the reveal is then dispatched as a
/// `ScrollIntent::Reveal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorRevealMode {
    /// Scroll only the minimum amount needed to keep the cursor visible.
    KeepVisible,
    /// Scroll only horizontally to keep the cursor visible.
    KeepHorizontalVisible,
    /// Center the cursor (or place it near the centerband).
    Center,
}

/// How a tab shows its text, the same in all its views. One byte: there are
/// thousands of views.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ViewLook(u8);

impl ViewLook {
    const LINE_NUMBERS: u8 = 1;
    const READING_WIDTH: u8 = 2;

    fn has(self, flag: u8) -> bool {
        self.0 & flag != 0
    }

    fn with(self, flag: u8, on: bool) -> Self {
        Self(if on { self.0 | flag } else { self.0 & !flag })
    }

    pub(crate) fn line_numbers(self) -> bool {
        self.has(Self::LINE_NUMBERS)
    }

    #[must_use]
    pub(crate) fn with_line_numbers(self, on: bool) -> Self {
        self.with(Self::LINE_NUMBERS, on)
    }

    /// With word wrap on, the text is a column of a readable width.
    pub(crate) fn reading_width(self) -> bool {
        self.has(Self::READING_WIDTH)
    }

    #[must_use]
    pub(crate) fn with_reading_width(self, on: bool) -> Self {
        self.with(Self::READING_WIDTH, on)
    }
}

#[derive(Clone)]
pub struct EditorViewState {
    pub id: ViewId,
    pub(crate) buffer_id: BufferId,
    zoom_factor: f32,
    /// Size of the font its rows were laid out in last.
    pub(crate) drawn_font_size: f32,
    pub(crate) look: ViewLook,
    pub(crate) editor_has_focus: bool,
    /// Input accepted while a bulk edit is prepared, replayed after publication.
    pub(crate) deferred_editor_events: Vec<egui::Event>,
    /// Wrap-aware display-row snapshot derived from the most recently painted
    /// galley. Single source of truth for wrap-aware row data on the view.
    /// None until the first frame paints.
    pub(crate) latest_display_snapshot: Option<DisplaySnapshot>,
    /// Document revision tag for `latest_display_snapshot`; lets the
    /// `take_previous_snapshot`/restore dance only restore stale snapshots
    /// when the buffer hasn't changed under them.
    pub(crate) latest_display_snapshot_revision: Option<u64>,
    pub(crate) layout_cache: LayoutCache,
    /// With Markdown on: the grid tables this view last drew, and the
    /// document revision they were laid out for. Edits made from outside the
    /// editor (the context menu) consult it before table rules apply.
    pub(crate) drawn_grids: Option<(u64, std::sync::Arc<PartedLayout>)>,
    pub(crate) cursor_range: Option<CursorRange>,
    /// Pixel-space horizontal goal retained across consecutive vertical cursor
    /// movements. This is view-local because the same buffer can be shown at
    /// different widths and with independent carets.
    cursor_horizontal_goal: Option<f32>,
    pub(crate) pending_cursor_range: Option<CursorRange>,
    /// Per-view scroll state. Single source of truth for scroll position,
    /// reveal requests, and viewport metrics.
    pub(crate) scroll: ScrollManager,
    /// With word wrap on, the last frame's canvas was wider than the pane
    /// (a wide grid table, or kept while scrolled sideways): the tile keeps
    /// the sideways offset and shows the horizontal scrollbar. Frame state,
    /// not persisted.
    pub(crate) wrapped_canvas_wide: bool,
    /// Queued scroll intents to be applied on the next render frame.
    pub(crate) pending_intents: Vec<ScrollIntent>,
    /// Pending cursor-reveal mode. Resolved into a `ScrollIntent::Reveal` by
    /// the renderer once the cursor's display rect is known.
    pending_cursor_reveal: Option<CursorRevealMode>,
    pub(crate) ime_preedit: Option<ImePreeditState>,
    pub(crate) search_highlights: SearchHighlightState,
    pub(crate) search_replacement_preview: Option<SearchReplacementPreview>,
    anchors: EditorViewAnchorState,
    pub(crate) caret_animation: CaretAnimationState,
    published_ime_output: Option<PublishedImeOutput>,
}

#[derive(Clone, Default)]
struct EditorViewAnchorState {
    /// Most recently allocated piece-tree anchor backing the scroll anchor
    /// (when one exists). Released by `upgrade_scroll_anchor_to_piece` before
    /// allocating a replacement so the piece tree's anchor registry does not
    /// grow unbounded.
    last_piece_anchor: Option<AnchorId>,
    cursor_anchor_range: Option<AnchoredCursorRange>,
    pending_cursor_anchor_range: Option<AnchoredCursorRange>,
    search_highlight_anchors: Vec<AnchoredSearchRange>,
    resolved_search_token: Option<crate::app::domain::buffer::HistoryToken>,
}

impl EditorViewState {
    fn with_id(id: ViewId, buffer_id: BufferId, look: ViewLook) -> Self {
        Self {
            id,
            buffer_id,
            zoom_factor: default_zoom_factor(),
            drawn_font_size: 0.0,
            look,
            editor_has_focus: false,
            deferred_editor_events: Vec::new(),
            latest_display_snapshot: None,
            latest_display_snapshot_revision: None,
            layout_cache: LayoutCache::default(),
            drawn_grids: None,
            cursor_range: None,
            cursor_horizontal_goal: None,
            pending_cursor_range: None,
            scroll: ScrollManager::new(),
            wrapped_canvas_wide: false,
            pending_intents: Vec::new(),
            pending_cursor_reveal: None,
            ime_preedit: None,
            search_highlights: SearchHighlightState::default(),
            search_replacement_preview: None,
            anchors: EditorViewAnchorState::default(),
            caret_animation: CaretAnimationState::default(),
            published_ime_output: None,
        }
    }

    /// Gives the view an id that no other has, and returns it.
    pub(crate) fn take_new_id(&mut self) -> ViewId {
        self.id = next_view_id();
        self.id
    }

    #[must_use]
    pub(crate) fn new(buffer_id: BufferId) -> Self {
        Self::with_id(next_view_id(), buffer_id, ViewLook::default())
    }

    #[must_use]
    pub(crate) fn restored(id: ViewId, buffer_id: BufferId, look: ViewLook) -> Self {
        register_existing_view_id(id);
        Self::with_id(id, buffer_id, look)
    }

    /// Upgrade the scroll anchor to a piece-tree-backed `ScrollAnchor::Piece`,
    /// pinned at the current top-of-viewport char offset on the given buffer.
    /// Subsequent edits to the buffer above the viewport will keep the anchor
    /// pointing at the same content.
    ///
    /// Releases the previously-stored piece anchor if any (the back-channel
    /// `set_editor_pixel_offset` overwrites the manager's anchor with a
    /// logical anchor each frame, dropping its `AnchorId`; without an
    /// explicit release here the piece tree's anchor registry would grow
    /// unbounded). The `display_row_offset` is preserved across the upgrade.
    pub(crate) fn upgrade_scroll_anchor_to_piece(
        &mut self,
        buffer: &mut crate::app::domain::BufferState,
    ) {
        if matches!(self.scroll.anchor(), ScrollAnchor::Piece { .. }) {
            return;
        }
        let Some(snapshot) = self.latest_display_snapshot.as_ref() else {
            return;
        };
        let metrics = self.scroll.metrics();
        if metrics.row_height <= 0.0 {
            return;
        }
        // Resolve the current top display row to a char offset via the
        // snapshot, then create a stable anchor at that offset.
        let pixel_y = self.editor_pixel_offset().y;
        let top_row = (pixel_y / metrics.row_height).floor().max(0.0);
        let row_count = snapshot.row_count();
        if row_count == 0 {
            return;
        }
        let Some(snapshot_row) = snapshot.row_for_document_row(top_row) else {
            return;
        };
        let Some(range) = snapshot.row_char_range(snapshot_row) else {
            return;
        };
        let char_offset = range.start as usize;
        let anchor_id = self.replace_scroll_piece_anchor(buffer, char_offset);
        let frac = self.scroll.anchor().display_row_offset();
        self.scroll.replace_anchor(ScrollAnchor::Piece {
            anchor: anchor_id,
            display_row_offset: frac,
        });
    }

    /// Queue a scroll intent. Applied during the next render frame in order.
    pub(crate) fn request_intent(&mut self, intent: ScrollIntent) {
        self.pending_intents.push(intent);
    }

    /// Request the cursor be revealed on the next render. `Center` dominates
    /// `KeepVisible` if both are requested before the next frame.
    pub(crate) fn request_cursor_reveal(&mut self, mode: CursorRevealMode) {
        self.pending_cursor_reveal = Some(merged_cursor_reveal_request(
            self.pending_cursor_reveal,
            mode,
        ));
    }

    #[must_use]
    pub(crate) fn cursor_reveal_mode(&self) -> Option<CursorRevealMode> {
        self.pending_cursor_reveal
    }

    pub(crate) fn clear_cursor_reveal(&mut self) {
        self.pending_cursor_reveal = None;
    }

    /// Take the view-owned piece anchor so its buffer can release it before
    /// this view is cleared, closed, or detached from the buffer context.
    pub(crate) fn take_piece_anchor_for_release(&mut self) -> Option<AnchorId> {
        let anchor = self.anchors.last_piece_anchor.take()?;
        if self.scroll.anchor().piece_anchor() == Some(anchor) {
            self.scroll.replace_anchor(ScrollAnchor::TOP);
        }
        Some(anchor)
    }

    pub(crate) fn take_runtime_anchors_for_release(&mut self) -> Vec<AnchorId> {
        let mut anchors = Vec::new();
        if let Some(anchor) = self.take_piece_anchor_for_release() {
            anchors.push(anchor);
        }
        anchors.extend(take_cursor_anchors(&mut self.anchors.cursor_anchor_range));
        anchors.extend(take_cursor_anchors(
            &mut self.anchors.pending_cursor_anchor_range,
        ));
        anchors.extend(take_search_anchors(
            &mut self.anchors.search_highlight_anchors,
        ));
        self.search_highlights.ranges.clear();
        self.search_highlights.active_range_index = None;
        self.search_replacement_preview = None;
        anchors
    }

    pub(crate) fn resolve_anchored_ranges(&mut self, buffer: &crate::app::domain::BufferState) {
        if let Some(cursor_range) =
            resolve_cursor_anchor_range(self.anchors.cursor_anchor_range, buffer)
        {
            self.cursor_range = Some(cursor_range);
        }
        if let Some(cursor_range) =
            resolve_cursor_anchor_range(self.anchors.pending_cursor_anchor_range, buffer)
        {
            self.pending_cursor_range = Some(cursor_range);
        }
        self.resolve_search_highlight_anchors(buffer);
    }

    pub(crate) fn sync_cursor_anchors_from_ranges(
        &mut self,
        buffer: &mut crate::app::domain::BufferState,
    ) {
        sync_optional_cursor_anchor_range(
            self.id,
            buffer,
            self.cursor_range,
            &mut self.anchors.cursor_anchor_range,
        );
        sync_optional_cursor_anchor_range(
            self.id,
            buffer,
            self.pending_cursor_range,
            &mut self.anchors.pending_cursor_anchor_range,
        );
    }

    pub(crate) fn set_cursor_range_anchored(
        &mut self,
        buffer: &mut crate::app::domain::BufferState,
        cursor_range: CursorRange,
    ) {
        self.set_cursor_range_anchored_with_horizontal_goal(buffer, cursor_range, None);
    }

    pub(crate) fn set_cursor_range_anchored_with_horizontal_goal(
        &mut self,
        buffer: &mut crate::app::domain::BufferState,
        cursor_range: CursorRange,
        horizontal_goal: Option<f32>,
    ) {
        self.cursor_range = Some(cursor_range);
        self.cursor_horizontal_goal = horizontal_goal.filter(|value| value.is_finite());
        sync_optional_cursor_anchor_range(
            self.id,
            buffer,
            self.cursor_range,
            &mut self.anchors.cursor_anchor_range,
        );
    }

    #[must_use]
    pub(crate) fn cursor_horizontal_goal(&self) -> Option<f32> {
        self.cursor_horizontal_goal
    }

    pub(crate) fn set_cursor_horizontal_goal(&mut self, horizontal_goal: Option<f32>) {
        self.cursor_horizontal_goal = horizontal_goal.filter(|value| value.is_finite());
    }

    pub(crate) fn clear_cursor_horizontal_goal(&mut self) {
        self.cursor_horizontal_goal = None;
    }

    pub(crate) fn set_pending_cursor_range_anchored(
        &mut self,
        buffer: &mut crate::app::domain::BufferState,
        cursor_range: CursorRange,
    ) {
        self.pending_cursor_range = Some(cursor_range);
        self.clear_cursor_horizontal_goal();
        sync_optional_cursor_anchor_range(
            self.id,
            buffer,
            self.pending_cursor_range,
            &mut self.anchors.pending_cursor_anchor_range,
        );
    }

    pub(crate) fn set_search_highlights_anchored(
        &mut self,
        buffer: &mut crate::app::domain::BufferState,
        highlights: SearchHighlightState,
    ) {
        if self.search_highlights.ranges == highlights.ranges
            && self.anchors.resolved_search_token == Some(buffer.document().history_token())
        {
            self.search_highlights.active_range_index = highlights.active_range_index;
            return;
        }
        release_anchors(
            buffer,
            take_search_anchors(&mut self.anchors.search_highlight_anchors),
        );
        let mut highlight_anchors = Vec::with_capacity(highlights.ranges.len());
        for range in &highlights.ranges {
            if range.start >= range.end {
                continue;
            }
            let start = buffer
                .document_mut()
                .piece_tree_mut()
                .create_anchor_with_owner(
                    range.start,
                    AnchorBias::Left,
                    AnchorOwner::search_endpoint(self.id),
                );
            let end = buffer
                .document_mut()
                .piece_tree_mut()
                .create_anchor_with_owner(
                    range.end,
                    AnchorBias::Right,
                    AnchorOwner::search_endpoint(self.id),
                );
            highlight_anchors.push(AnchoredSearchRange { start, end });
        }
        self.search_highlights = highlights;
        self.anchors.search_highlight_anchors = highlight_anchors;
        self.anchors.resolved_search_token = Some(buffer.document().history_token());
    }

    pub(crate) fn clear_search_highlights_for_release(&mut self) -> Vec<AnchorId> {
        self.search_highlights.ranges.clear();
        self.search_highlights.active_range_index = None;
        self.search_replacement_preview = None;
        take_search_anchors(&mut self.anchors.search_highlight_anchors)
    }

    pub(crate) fn set_search_replacement_preview(
        &mut self,
        preview: Option<SearchReplacementPreview>,
    ) {
        self.search_replacement_preview = preview;
    }

    /// Pixel-space scroll offset derived from the per-view `ScrollManager`.
    /// Useful at the egui-wrapper boundary while phase 4 wiring is in flight.
    ///
    /// Note: for `ScrollAnchor::Piece` anchors this returns only the fractional
    /// row offset (≈ 0) because resolving the piece anchor requires the
    /// owning buffer. Use [`Self::editor_pixel_offset_resolved`] from a
    /// renderer that has buffer access for correct piece-anchor results.
    #[must_use]
    pub(crate) fn editor_pixel_offset(&self) -> egui::Vec2 {
        let metrics = self.scroll.metrics();
        let anchor = self.scroll.anchor();
        // For the v1 logical fallback we can compute pixel offset locally;
        // for piece-tree-backed anchors the renderer must resolve the anchor
        // through the active document + DisplaySnapshot, so we surface 0 here
        // and let the renderer override via `set_editor_pixel_offset`.
        let row = match anchor {
            crate::app::ui::scrolling::ScrollAnchor::Logical {
                logical_line,
                display_row_offset,
                ..
            } => logical_line as f32 + display_row_offset,
            crate::app::ui::scrolling::ScrollAnchor::Piece {
                display_row_offset, ..
            } => display_row_offset,
        };
        let y = row * metrics.row_height.max(0.0);
        egui::vec2(self.scroll.horizontal_px(), y)
    }

    /// Pixel-space scroll offset, resolving piece-tree-backed anchors through
    /// the given buffer + the view's latest `DisplaySnapshot`. Use this at
    /// renderer boundaries where the buffer is available so anchor stickiness
    /// is preserved across edits above the viewport.
    #[must_use]
    pub(crate) fn editor_pixel_offset_resolved(
        &self,
        buffer: &crate::app::domain::BufferState,
    ) -> egui::Vec2 {
        use crate::app::ui::scrolling::display_aware_anchor_to_row;
        let snapshot = self.latest_display_snapshot.as_ref();
        let resolve = |id| buffer.document().piece_tree().anchor_position(id);
        let anchor_to_row = display_aware_anchor_to_row(snapshot, resolve);
        let y = self.scroll.pixel_offset_y(anchor_to_row);
        egui::vec2(self.scroll.horizontal_px(), y)
    }

    /// Update the per-view scroll position from a pixel offset (e.g. coming
    /// out of the underlying egui ScrollArea). Resolves through the scroll
    /// manager's intent path for consistency.
    pub(crate) fn set_editor_pixel_offset(&mut self, offset: egui::Vec2) {
        use crate::app::ui::scrolling::{Axis, naive_anchor_to_row, naive_row_to_anchor};
        self.scroll.apply_intent(
            ScrollIntent::ScrollbarTo {
                axis: Axis::Y,
                offset_pixels: offset.y,
            },
            naive_anchor_to_row,
            naive_row_to_anchor,
        );
        self.scroll.apply_intent(
            ScrollIntent::ScrollbarTo {
                axis: Axis::X,
                offset_pixels: offset.x,
            },
            naive_anchor_to_row,
            naive_row_to_anchor,
        );
    }

    /// Update the per-view scroll position from a pixel offset while using
    /// the latest display snapshot to seed a piece-tree-backed vertical
    /// anchor. Falls back to logical mapping until a snapshot is available.
    pub(crate) fn set_editor_pixel_offset_resolved(
        &mut self,
        buffer: &mut crate::app::domain::BufferState,
        offset: egui::Vec2,
    ) {
        let Some(anchor) = self.anchor_for_pixel_offset(buffer, offset) else {
            self.set_editor_pixel_offset(offset);
            return;
        };

        self.scroll.replace_anchor(anchor);
        self.set_horizontal_pixel_offset(offset.x);
    }

    fn anchor_for_pixel_offset(
        &mut self,
        buffer: &mut crate::app::domain::BufferState,
        offset: egui::Vec2,
    ) -> Option<ScrollAnchor> {
        let (row_start, display_row_offset) = {
            let snapshot = self.latest_display_snapshot.as_ref()?;
            let metrics = self.scroll.metrics();
            if metrics.row_height <= 0.0 || snapshot.row_count() == 0 {
                return None;
            }

            let row = (offset.y / metrics.row_height).max(0.0);
            // The display snapshot only covers the rendered slice (visible rows +
            // overscan). If the requested row is outside that window, fall back
            // to the naive logical mapping in `set_editor_pixel_offset` — the
            // piece anchor would otherwise be capped to the slice's last row,
            // which silently bounds vertical scroll to the slice end.
            let snapshot_row = snapshot.row_for_document_row(row)?;
            let row_range = snapshot.row_char_range(snapshot_row)?;
            let document_row = snapshot
                .document_row_for_snapshot_row(snapshot_row)
                .unwrap_or_else(|| row.floor());
            (row_range.start as usize, (row - document_row).max(0.0))
        };
        let anchor_id = self.replace_scroll_piece_anchor(buffer, row_start);
        Some(ScrollAnchor::Piece {
            anchor: anchor_id,
            display_row_offset,
        })
    }

    /// Releases the previous scroll piece anchor before allocating a fresh one
    /// at `char_offset`, so repeated scrolling never accumulates anchors.
    fn replace_scroll_piece_anchor(
        &mut self,
        buffer: &mut crate::app::domain::BufferState,
        char_offset: usize,
    ) -> AnchorId {
        let piece_tree = buffer.document_mut().piece_tree_mut();
        if let Some(previous) = self.anchors.last_piece_anchor.take() {
            piece_tree.release_anchor(previous);
        }
        let anchor_id = piece_tree.create_anchor_with_owner(
            char_offset,
            crate::app::domain::AnchorBias::Left,
            AnchorOwner::view_scroll(self.id),
        );
        self.anchors.last_piece_anchor = Some(anchor_id);
        anchor_id
    }

    /// Scrolls the view back to x = 0.
    pub(crate) fn clear_horizontal_offset(&mut self) {
        self.set_horizontal_pixel_offset(0.0);
    }

    fn set_horizontal_pixel_offset(&mut self, offset_x: f32) {
        use crate::app::ui::scrolling::{Axis, naive_anchor_to_row, naive_row_to_anchor};
        self.scroll.apply_intent(
            ScrollIntent::ScrollbarTo {
                axis: Axis::X,
                offset_pixels: offset_x,
            },
            naive_anchor_to_row,
            naive_row_to_anchor,
        );
    }

    pub(crate) fn mark_ime_output(&mut self, rect: egui::Rect, cursor_rect: egui::Rect) -> bool {
        let next = PublishedImeOutput { rect, cursor_rect };
        if self.published_ime_output == Some(next) {
            return false;
        }

        self.published_ime_output = Some(next);
        true
    }

    pub(crate) fn clear_ime_output(&mut self) {
        self.published_ime_output = None;
    }
}

fn merged_cursor_reveal_request(
    current: Option<CursorRevealMode>,
    requested: CursorRevealMode,
) -> CursorRevealMode {
    match (current, requested) {
        (Some(CursorRevealMode::Center), _) | (_, CursorRevealMode::Center) => {
            CursorRevealMode::Center
        }
        (Some(CursorRevealMode::KeepVisible), _) | (_, CursorRevealMode::KeepVisible) => {
            CursorRevealMode::KeepVisible
        }
        _ => CursorRevealMode::KeepHorizontalVisible,
    }
}
pub(crate) fn next_view_id() -> ViewId {
    NEXT_VIEW_ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn register_existing_view_id(id: ViewId) {
    NEXT_VIEW_ID.fetch_max(id.saturating_add(1), Ordering::Relaxed);
}

pub(crate) const MIN_ZOOM_FACTOR: f32 = 0.25;
pub(crate) const MAX_ZOOM_FACTOR: f32 = 4.0;

#[must_use]
pub(crate) const fn default_zoom_factor() -> f32 {
    1.0
}

impl EditorViewState {
    #[must_use]
    pub(crate) fn zoom_factor(&self) -> f32 {
        self.zoom_factor
    }

    #[must_use]
    pub(crate) fn zoom_label(&self) -> String {
        format!("{:.0}%", self.zoom_factor * 100.0)
    }

    #[must_use]
    pub(crate) fn effective_font_size(&self, base_size: f32) -> f32 {
        base_size * self.zoom_factor
    }

    /// Zoom belongs to a view, never to its buffer or the global font setting.
    pub(crate) fn set_zoom_factor(&mut self, factor: f32) -> bool {
        let factor = if factor.is_finite() {
            factor.clamp(MIN_ZOOM_FACTOR, MAX_ZOOM_FACTOR)
        } else {
            default_zoom_factor()
        };
        if self.zoom_factor == factor {
            return false;
        }
        self.zoom_factor = factor;
        self.layout_cache.clear();
        self.clear_cursor_horizontal_goal();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{CursorRevealMode, EditorViewState, merged_cursor_reveal_request};

    #[test]
    fn center_cursor_reveal_request_dominates_pending_modes() {
        assert_eq!(
            merged_cursor_reveal_request(
                Some(CursorRevealMode::KeepVisible),
                CursorRevealMode::Center
            ),
            CursorRevealMode::Center
        );
        assert_eq!(
            merged_cursor_reveal_request(
                Some(CursorRevealMode::Center),
                CursorRevealMode::KeepHorizontalVisible
            ),
            CursorRevealMode::Center
        );
    }

    #[test]
    fn keep_visible_cursor_reveal_request_dominates_horizontal_only() {
        assert_eq!(
            merged_cursor_reveal_request(
                Some(CursorRevealMode::KeepHorizontalVisible),
                CursorRevealMode::KeepVisible,
            ),
            CursorRevealMode::KeepVisible
        );
    }

    #[test]
    fn zoom_is_bounded_and_relative_to_the_configured_font_size() {
        let mut view = EditorViewState::new(1);
        assert_eq!(view.zoom_label(), "100%");
        assert!(!view.set_zoom_factor(1.0));
        view.set_zoom_factor(1.25);
        assert_eq!(view.zoom_label(), "125%");
        assert_eq!(view.effective_font_size(14.0), 17.5);
        assert_eq!(view.effective_font_size(20.0), 25.0);
        for (factor, expected) in [
            (0.0, 0.25),
            (100.0, 4.0),
            (f32::NAN, 1.0),
            (f32::INFINITY, 1.0),
        ] {
            view.set_zoom_factor(factor);
            assert_eq!(view.zoom_factor(), expected);
        }
    }
}
