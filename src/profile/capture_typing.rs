//! The keystroke after a session capture. A capture shares the document's
//! piece tree with the save that is still writing it, and an edit to a shared
//! tree copies it first, so the cost is in the edit and only while the
//! capture lives. The save copies the tree of a shown document as it starts;
//! that is neither the capture nor the edit, and not on the UI thread.
use super::history_replay::type_in_buffer;
use crate::app::domain::{BufferState, CharCursor, CursorRange, WorkspaceTab};
use crate::app::services::session_store::SessionPersistRequest;
use std::hint::black_box;
use std::time::{Duration, Instant};

/// Whether the document's caret is anchored in the text, as in every
/// document that has been shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapturedDocument {
    Anchored,
    Unanchored,
}

impl CapturedDocument {
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Anchored => "anchored",
            Self::Unanchored => "unanchored",
        }
    }
}

pub struct CaptureTypingFixture {
    tabs: Vec<WorkspaceTab>,
}

impl CaptureTypingFixture {
    /// One untitled document broken into at least `fragments` pieces.
    #[must_use]
    pub fn new(fragments: usize, document: CapturedDocument) -> Self {
        let mut buffer = BufferState::new(
            "captured.txt".to_owned(),
            super::fixtures::text(super::MB, 0x2d17_90c3),
            None,
        );
        for index in 0..fragments {
            let length = buffer.document().piece_tree().len_chars();
            let at = (index * 131) % length;
            buffer
                .document_mut()
                .insert_direct(at, "fragment café 東京\n");
        }
        buffer.refresh_text_metadata();
        let mut tab = WorkspaceTab::new(buffer);
        if document == CapturedDocument::Anchored {
            let view_id = tab.layout.active_view_id;
            let (buffer, view) = tab.buffer_and_view_mut(view_id).expect("the shown view");
            view.set_cursor_range_anchored(buffer, CursorRange::one(CharCursor::new(7)));
        }
        Self { tabs: vec![tab] }
    }

    /// Captures the session, then types one character while the capture is
    /// still held, as during a save; returns the capture's and the edit's time.
    pub fn capture_then_type(&mut self) -> (Duration, Duration) {
        let started = Instant::now();
        let mut request = SessionPersistRequest::capture(&self.tabs, 0, 16.0, false);
        let captured = started.elapsed();
        request.leave_documents();
        let started = Instant::now();
        type_in_buffer(self.tabs[0].active_buffer_mut(), "x");
        let typed = started.elapsed();
        drop(black_box(request));
        (captured, typed)
    }
}

#[cfg(test)]
mod tests {
    use super::{CaptureTypingFixture, CapturedDocument};

    #[test]
    fn typing_after_a_capture_edits_a_fragmented_document() {
        for document in [CapturedDocument::Anchored, CapturedDocument::Unanchored] {
            let mut fixture = CaptureTypingFixture::new(200, document);
            let length = |fixture: &CaptureTypingFixture| {
                let tree = fixture.tabs[0].active_buffer().document().piece_tree();
                assert!(tree.metrics().pieces > 200, "{document:?}");
                assert_eq!(
                    tree.has_live_anchors(),
                    document == CapturedDocument::Anchored
                );
                tree.len_chars()
            };
            let before = length(&fixture);
            let _ = fixture.capture_then_type();
            assert_eq!(length(&fixture), before + 1);
        }
    }
}
