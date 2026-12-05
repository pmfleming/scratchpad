//! Word wrap with a grid table wider than the pane (Markdown on): the
//! canvas widens to the table, the editor scrolls sideways with its usual
//! offset and scrollbar, and ordinary text keeps wrapping at the pane's
//! width (the editor sizes its body from the content's edge, so the wrap
//! width never depends on the sideways offset).
//!
//! The canvas never shrinks while the view is scrolled sideways. When the
//! wide table leaves the laid-out slice with x > 0, shrinking the canvas
//! would clamp the offset and snap the view to x = 0 in one frame, so the
//! canvas keeps its width until x is back at 0 (the user scrolls back, or a
//! caret reveal returns to the line start), and then returns to the pane's.
//!
//! With Markdown off, or word wrap off, nothing here applies: the offset is
//! 0 and the canvas is the pane's with word wrap on, as before.
use crate::app::domain::{EditorViewState, ViewId, WorkspaceTab};
use crate::app::ui::editor_content::{EditorContentOutcome, EditorContentStyle};
use crate::app::ui::scrolling::ScrollAreaOutput;

/// How one frame treats the sideways axis with word wrap on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct WrappedCanvas {
    /// Keep the sideways offset and show the horizontal scrollbar: the
    /// previous frame's canvas was wider than the pane.
    pub(super) scrolls_sideways: bool,
    /// The width the canvas keeps while scrolled sideways; 0 for none.
    pub(super) kept_width: f32,
}

impl WrappedCanvas {
    /// This frame's treatment for `view`, from what its last frame drew.
    pub(super) fn for_view(view: &EditorViewState, style: &EditorContentStyle<'_>) -> Self {
        let scrolls_sideways = style.text_edit.word_wrap
            && style.text_edit.markdown.is_some()
            && view.wrapped_canvas_wide;
        let kept_width = if scrolls_sideways && view.scroll.horizontal_px() > 0.0 {
            view.scroll.extent().max_line_width
        } else {
            0.0
        };
        Self {
            scrolls_sideways,
            kept_width,
        }
    }

    /// [`Self::content_width`] for a frame's scroll area output.
    pub(super) fn width_for(self, output: &ScrollAreaOutput<EditorContentOutcome>) -> f32 {
        let pane = output.inner_rect.width();
        self.content_width(output.content_size.x, pane, output.inner.wider_than_pane)
    }

    /// The scroll content's width with word wrap on: the pane's, or the
    /// larger of the pane's and the `measured` content (gutter, editor and
    /// padding) while the editor is wider than the pane or the canvas is
    /// kept.
    pub(super) fn content_width(self, measured: f32, pane: f32, wider_than_pane: bool) -> f32 {
        if wider_than_pane || self.kept_width > 0.0 {
            measured.max(pane)
        } else {
            pane
        }
    }
}

/// Remembers whether this frame drew a word-wrapped canvas wider than the
/// pane, for the next frame's [`WrappedCanvas::for_view`].
pub(super) fn record(
    tab: &mut WorkspaceTab,
    view_id: ViewId,
    word_wrap: bool,
    width: f32,
    pane: f32,
) {
    if let Some(view) = tab.layout.view_mut(view_id) {
        view.wrapped_canvas_wide = word_wrap && width > pane + 0.5;
    }
}

#[cfg(test)]
mod tests {
    use super::WrappedCanvas;

    #[test]
    fn the_canvas_widens_for_a_wide_table_and_is_kept_while_scrolled() {
        let none = WrappedCanvas::default();
        assert_eq!(none.content_width(1300.0, 1200.0, false), 1200.0);
        assert_eq!(none.content_width(1300.0, 1200.0, true), 1300.0);
        assert_eq!(none.content_width(900.0, 1200.0, true), 1200.0);
        let kept = WrappedCanvas {
            scrolls_sideways: true,
            kept_width: 2400.0,
        };
        assert_eq!(kept.content_width(2400.0, 1200.0, false), 2400.0);
    }
}
