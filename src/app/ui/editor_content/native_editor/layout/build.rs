//! Laying a slice out on a layout-cache miss, and reusing a cached layout:
//! in parts when Markdown proves grid tables in the slice, else plain.
use super::{
    BufferState, EditorViewState, LayoutCacheKey, ParagraphGalleys, PartedLayout, TextEditOptions,
    ViewportTextSlice, highlighting, table,
};
use crate::app::domain::markdown::GridTable;
use eframe::egui;
use std::sync::Arc;

pub(super) fn should_warm_nearby_slices(
    options: TextEditOptions<'_>,
    cache_was_warm: bool,
    buffer: &BufferState,
) -> bool {
    options.warm_layout_cache
        && cache_was_warm
        && !buffer.show_control_chars
        && !crate::app::memory_budget::over_budget(
            crate::app::memory_budget::BudgetCategory::Layout,
        )
}

/// A galley and, when it was joined from parts, its parts.
pub(super) type SliceGalley = (Arc<egui::Galley>, Option<Arc<PartedLayout>>);

/// Starts the frame's work on `view`'s layouts: records egui's current
/// fonts, so a galley kept from an earlier frame is re-validated before it is
/// painted if they changed since it was laid out.
pub(super) fn note_fonts(ui: &egui::Ui, view: &mut EditorViewState) {
    view.layout_cache
        .note_fonts(crate::app::domain::FontsEpoch::current(ui.ctx()));
}

/// The cached layout for `key`, current for this frame; `None` on a miss,
/// or when a joined galley's columns no longer line up.
pub(super) fn cached_layout(
    ui: &egui::Ui,
    view: &mut EditorViewState,
    key: &LayoutCacheKey,
) -> Option<SliceGalley> {
    let found = view
        .layout_cache
        .get_with_parts(key, |(galley, parts)| match parts {
            // Our cache outlives egui's font atlas: after the fonts changed
            // (atlas rollover, display scale, new fonts), the mesh's glyph
            // UVs and metrics are stale even though the text and options are
            // not. Lay the job out again.
            None => Some(ui.fonts_mut(|fonts| fonts.layout_job((*galley.job).clone()))),
            // A joined galley's own job cannot rebuild it: re-validate its parts.
            Some(parts) => table::revalidate(ui, parts),
        });
    if found.is_some() {
        crate::app::capacity_metrics::record_layout_cache_hit();
    }
    found
}

/// What a slice is laid out from on a cache miss.
pub(super) struct SliceLayout<'a> {
    pub(super) slice: &'a ViewportTextSlice<'a>,
    /// The display text (the slice, possibly projected).
    pub(super) text: &'a str,
    pub(super) highlights: highlighting::GalleyHighlights<'a>,
    pub(super) wrap_width: f32,
    /// Width of the text area.
    pub(super) pane_width: f32,
    /// The slice's grid tables (none with Markdown off or a display
    /// projection, which shows the text other than as written).
    pub(super) tables: &'a [Arc<GridTable>],
    /// The view laid out for (none when warming): grid tables nearest its
    /// caret go first when the frame cannot lay them all out, and the rows
    /// of its last layout are laid out already.
    pub(super) view: Option<&'a EditorViewState>,
}

/// Lays a slice out: in parts when Markdown proves grid tables in it, else
/// exactly as plain text. Paragraphs laid out for the view's last layout are
/// reused from `paragraphs`.
pub(super) fn build_slice_layout(
    ui: &egui::Ui,
    buffer: &BufferState,
    options: TextEditOptions<'_>,
    request: SliceLayout<'_>,
    paragraphs: &mut ParagraphGalleys,
) -> SliceGalley {
    if options.markdown.is_some()
        && let Some((galley, parts)) =
            parted_slice_layout(ui, buffer, options, &request, paragraphs)
    {
        return (galley, Some(Arc::new(parts)));
    }
    let galley = highlighting::build_galley(
        ui,
        request.text,
        options,
        request.highlights,
        request.wrap_width,
        paragraphs,
    );
    (galley, None)
}

/// The slice laid out in parts, when the locator proves grid tables in it
/// that fit (Markdown on only).
fn parted_slice_layout(
    ui: &egui::Ui,
    buffer: &BufferState,
    options: TextEditOptions<'_>,
    request: &SliceLayout<'_>,
    paragraphs: &mut ParagraphGalleys,
) -> Option<(Arc<egui::Galley>, PartedLayout)> {
    let focus = table::Focus {
        visible: request.slice.visible.clone(),
        caret: request
            .view
            .and_then(|view| view.cursor_range)
            .map(|cursor| cursor.primary.index),
    };
    let drawn = request.view.and_then(|view| view.drawn_grids.as_ref());
    table::build(
        ui,
        options,
        &table::PartedRequest {
            text: request.text,
            first_line: request.slice.start_line,
            highlights: request.highlights.clone(),
            wrap_width: request.wrap_width,
            pane_width: request.pane_width,
            tables: request.tables,
            focus: &focus,
            tree: buffer.document().piece_tree(),
            drawn: drawn.map(|(_, parts)| parts.as_ref()),
        },
        paragraphs,
    )
}

/// The grid tables of `slice` (Markdown on only; none for a slice that
/// cannot be laid out in parts).
pub(super) fn slice_grid_tables(
    buffer: &BufferState,
    options: TextEditOptions<'_>,
    slice: &ViewportTextSlice<'_>,
    tables_eligible: bool,
) -> Vec<Arc<GridTable>> {
    let eligible = tables_eligible && slice.virtual_width.is_none();
    table::grid_tables(
        options,
        buffer.document().piece_tree(),
        &slice.text,
        slice.start_line,
        eligible,
    )
}

/// Whether warming may lay `slice` out ahead of time: not when it holds a
/// grid table (Markdown on). A table's first layout (cell widths, a parted
/// galley) is the costly one; warming the slices above and below the
/// frame's own could put three such layouts in one frame, past its budget.
/// The slice is laid out, once, when it is shown (decision D4).
pub(super) fn may_warm(
    buffer: &BufferState,
    options: TextEditOptions<'_>,
    slice: &ViewportTextSlice<'_>,
) -> bool {
    options.markdown.is_none() || slice_grid_tables(buffer, options, slice, true).is_empty()
}

/// Caches a layout built on a miss, unless it is provisional (a grid table
/// was left as plain source for a later frame's budget): that one is not
/// cached, so no key can serve it as final, and another frame is requested
/// to finish it. Whether it was cached.
pub(super) fn keep_layout(
    ui: &egui::Ui,
    view: &mut EditorViewState,
    key: LayoutCacheKey,
    built: &SliceGalley,
    text_bytes: usize,
) -> bool {
    if built.1.as_deref().is_some_and(|parts| parts.deferred > 0) {
        ui.ctx().request_repaint();
        return false;
    }
    insert_layout(view, key, built, text_bytes);
    true
}

pub(super) fn insert_layout(
    view: &mut EditorViewState,
    key: LayoutCacheKey,
    built: &SliceGalley,
    text_bytes: usize,
) {
    let (galley, tables) = built;
    let bytes = text_bytes + tables.as_deref().map_or(0, PartedLayout::approximate_bytes);
    view.layout_cache
        .insert_with_parts(key, Arc::clone(galley), bytes, tables.clone());
}
