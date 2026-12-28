use crate::app::domain::PartedLayout;
use crate::app::ui::scrolling::DisplaySnapshot;

const ROW_HEIGHT_EPSILON: f32 = 0.01;

/// Blank rows a view can scroll to below the last line.
pub(crate) const EOF_TAIL_ROWS: f32 = 3.0;

/// The blank room below text `text_height` tall. Text that fits the view has
/// none, or a short file would scroll.
pub(crate) fn eof_tail_height(text_height: f32, viewport_height: f32, row_height: f32) -> f32 {
    if text_height > viewport_height {
        EOF_TAIL_ROWS * row_height
    } else {
        0.0
    }
}

pub(crate) fn content_height(
    line_count: usize,
    row_height: f32,
    measured_display_height: f32,
    viewport_height: f32,
) -> f32 {
    let row_height = row_height.max(0.0);
    let logical_height = (line_count.max(1) as f32 * row_height).max(row_height);
    let text_height = logical_height.max(measured_display_height.max(1.0));
    (text_height + eof_tail_height(text_height, viewport_height, row_height)).ceil()
}

/// The rows of a slice that has grids, and where scrolling has them.
#[derive(Clone, Copy)]
pub(crate) struct DrawnRows<'a> {
    pub(crate) parts: &'a PartedLayout,
    /// Its first scroll row.
    pub(crate) first_row: i64,
    pub(crate) row_height: f32,
}

impl DrawnRows<'_> {
    /// The scroll offset at which what is on screen at `top` has moved by
    /// `distance` points (see `PartedLayout::travel`).
    pub(crate) fn travel(&self, top: f32, distance: f32) -> f32 {
        self.parts
            .travel(top, distance, self.first_row, self.row_height)
    }

    /// What the rows drawn last say about how far a view scrolls when table
    /// lines of several rows are among them: the content height that ends the
    /// scrolling with the usual blank rows below the last line, `below_view`
    /// being how far the text goes below the view's bottom at scroll offset
    /// `top`.
    pub(crate) fn end_offset(&self, top: f32, below_view: f32) -> f32 {
        let at_end = self.travel(top, below_view);
        if at_end <= 0.0 {
            return 0.0; // All of it fits the view.
        }
        self.travel(top, below_view + EOF_TAIL_ROWS * self.row_height)
    }
}

/// The content y of the bottom of a slice `slice_height` tall drawn from
/// content y `slice_top`.
pub(crate) fn based_slice_height(slice_top: f32, slice_height: f32) -> f32 {
    slice_top + slice_height.max(1.0)
}

pub(crate) fn scroll_content_height(
    line_count: usize,
    row_height: f32,
    viewport_height: f32,
    display_snapshot: Option<&DisplaySnapshot>,
) -> f32 {
    // Soft-wrapped rows are only known after text layout, so the scroll frame
    // uses the latest display snapshot as a lower bound while the native editor
    // uses the same content-height policy for its allocated text rect. Keeping
    // both layers on this shared extent prevents wheel, scrollbar, reveal, and
    // drag-autoscroll paths from clamping to different EOF positions.
    let snapshot = display_snapshot.filter(|snapshot| measured_at(snapshot, row_height));
    if let Some(end) = snapshot.and_then(DisplaySnapshot::end_offset) {
        return end + viewport_height;
    }
    let measured_display_height = snapshot
        .map(DisplaySnapshot::content_height)
        .filter(|height| height.is_finite() && *height > 0.0)
        .unwrap_or(0.0);
    content_height(
        line_count,
        row_height,
        measured_display_height,
        viewport_height,
    )
}

fn measured_at(snapshot: &DisplaySnapshot, row_height: f32) -> bool {
    (snapshot.row_height() - row_height).abs() < ROW_HEIGHT_EPSILON
}

#[cfg(test)]
mod tests {
    use super::{based_slice_height, content_height, eof_tail_height};

    #[test]
    fn eof_tail_is_three_rows_below_text_taller_than_the_view() {
        assert_eq!(eof_tail_height(601.0, 600.0, 20.0), 60.0);
        assert_eq!(eof_tail_height(600.0, 600.0, 20.0), 0.0);
    }

    #[test]
    fn based_slice_height_adds_the_slice_top() {
        assert_eq!(based_slice_height(200.0, 55.0), 255.0);
    }

    #[test]
    fn content_height_uses_measured_display_height_when_it_exceeds_logical_lines() {
        assert_eq!(content_height(10, 20.0, 235.2, 200.0), 296.0);
    }

    #[test]
    fn content_height_falls_back_to_logical_lines_without_measurement() {
        assert_eq!(content_height(10, 20.0, 0.0, 200.0), 200.0);
    }
}
