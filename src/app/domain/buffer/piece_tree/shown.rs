//! Text that a frame of the window shows. The frame goes on without what the
//! disk does not deliver in time.
use super::storage::TextPin;
use super::{Piece, PieceTreeCharPosition, PieceTreeLite, query};
use std::ops::Range;
use std::sync::Arc;

/// Reads a frame starts before it looks at no further text.
const READS_AT_ONCE: usize = 8;

impl PieceTreeLite {
    /// Whether the text needed to find `lines` is there. `held` keeps what is
    /// there in memory until the rest is, too. Text that cannot be read counts
    /// as there: reading it says what is wrong.
    pub(crate) fn lines_ready(&self, lines: Range<usize>, held: &mut TextPin) -> bool {
        self.store().is_none()
            || self.len_chars() == 0
            || self.pieces_ready(self.pieces_of_lines(lines), held)
    }

    /// [`Self::lines_ready`] for the text of `range`.
    pub(crate) fn range_ready(&self, range: Range<usize>, held: &mut TextPin) -> bool {
        self.store().is_none()
            || self.len_chars() == 0
            || range.start > range.end
            || range.end > self.len_chars()
            || self.pieces_ready(self.pieces_touching(range), held)
    }

    fn pieces_ready<'a>(
        &self,
        pieces: impl Iterator<Item = &'a Piece>,
        held: &mut TextPin,
    ) -> bool {
        let mut missing = 0;
        let mut last = std::ptr::null();
        for piece in pieces {
            self.storage.visit_stored(piece.byte_span(), |chunk| {
                // Edited text has many pieces of one chunk after each other.
                if missing == READS_AT_ONCE || std::ptr::eq(Arc::as_ptr(chunk), last) {
                    return;
                }
                last = Arc::as_ptr(chunk);
                match chunk.load_for_frame() {
                    Ok(Some(body)) => held.bodies.push(body),
                    Ok(None) => missing += 1,
                    Err(_) => {}
                }
            });
            if missing == READS_AT_ONCE {
                break;
            }
        }
        missing == 0
    }

    /// The line of `offset`, or `None` while its text is missing or when it
    /// cannot be read.
    pub(crate) fn shown_line_index(&self, offset: usize) -> Option<usize> {
        let offset = offset.min(self.len_chars());
        let ready = self.range_ready(offset..offset, &mut TextPin::default());
        ready
            .then(|| self.try_line_index_at_offset(offset).ok())
            .flatten()
    }

    /// The line and column of `offset`; see [`Self::shown_line_index`].
    pub(crate) fn shown_position(&self, offset: usize) -> Option<PieceTreeCharPosition> {
        let offset = offset.min(self.len_chars());
        let line = self.shown_line_index(offset)?;
        if !self.lines_ready(line..line, &mut TextPin::default()) {
            return None;
        }
        let _caret = self.pin_range(offset..offset).ok()?;
        let _line = self.pin_lines(line..line).ok()?;
        Some(query::char_position(self, offset))
    }
}
