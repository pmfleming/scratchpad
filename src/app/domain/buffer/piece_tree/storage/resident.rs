//! Reads of text that is already in memory. They never read the store, wait
//! for a read in progress or fault the document, so optional work (such as
//! classifying an edit for the Markdown fence index) can use them at any
//! point of an edit: text that is not resident just comes back as `None`.
use super::{ByteSpan, ChunkText, PieceTreeStorage, PieceTreeText, TextPin};
use std::io;
use std::sync::Arc;

impl PieceTreeStorage {
    /// Pins `span` if every body behind it is in memory now.
    pub(in crate::app::domain::buffer::piece_tree) fn pin_resident_span(
        &self,
        span: ByteSpan,
    ) -> Option<TextPin> {
        self.pin_span_inner(span, false, resident).ok()
    }

    /// The text of `span` if every body behind it is in memory now.
    pub(in crate::app::domain::buffer::piece_tree) fn resident_text_for_span(
        &self,
        span: ByteSpan,
    ) -> Option<PieceTreeText<'_>> {
        let pin = self.pin_span_inner(span, true, resident).ok()?;
        Some(self.text_from_pin(span, pin))
    }
}

fn resident(text: &ChunkText) -> io::Result<Arc<String>> {
    text.resident()
        .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "text is not in memory"))
}
