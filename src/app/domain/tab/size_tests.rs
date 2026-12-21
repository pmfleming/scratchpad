//! A tab holds its buffer and views by value. Splitting a view moves the
//! view (built, then pushed into the tab's list, which reallocates), and
//! reordering or restoring tabs moves whole tabs: thousands of them at a
//! time in a large session, so a few bytes more per value show as time in
//! the tab and split probes. A field added here fails this test first;
//! one that only a drawn view or an edited document needs belongs behind
//! the pointer that type already has (`LayoutCache`'s `drawn`,
//! `TextDocument`'s edit logs). Measured on 64-bit Linux, where the probes
//! run; other targets lay out some standard types differently.
use crate::app::domain::view::LayoutCache;
use crate::app::domain::{BufferState, EditorViewState, PaneNode, TextDocument, WorkspaceTab};
use std::mem::size_of;

#[test]
fn tabs_views_and_buffers_are_no_larger_than_measured() {
    for (label, size, limit) in [
        ("EditorViewState", size_of::<EditorViewState>(), 712),
        ("LayoutCache", size_of::<LayoutCache>(), 40),
        ("WorkspaceTab", size_of::<WorkspaceTab>(), 936),
        ("BufferState", size_of::<BufferState>(), 848),
        ("TextDocument", size_of::<TextDocument>(), 264),
        ("PaneNode", size_of::<PaneNode>(), 24),
    ] {
        assert!(size <= limit, "{label}: {size} bytes, at most {limit}");
    }
}
