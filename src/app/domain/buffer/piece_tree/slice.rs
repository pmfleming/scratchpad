use super::{
    ByteSpan, Piece, PieceTreeInternalNode, PieceTreeLeaf, PieceTreeLite, PieceTreeSpan,
    PieceTreeText, byte_index_for_char_offset, byte_range_for_char_range,
};
use std::{io, ops::Range};

mod previews;
pub(super) use previews::{
    previews_for_matches_in_contiguous_text, previews_for_matches_in_piece_spans,
};

// Both byte and character spans walk the same pieces, without buffering text.
pub(super) struct Pieces<'a> {
    nodes: std::slice::Iter<'a, PieceTreeInternalNode>,
    leaves: std::slice::Iter<'a, PieceTreeLeaf>,
    pieces: std::slice::Iter<'a, Piece>,
}

impl<'a> Pieces<'a> {
    pub(super) fn new(tree: &'a PieceTreeLite, node: usize, leaf: usize) -> Self {
        let mut nodes = tree.root.nodes[node..].iter();
        let leaves = nodes.next().map_or(&[][..], |node| &node.leaves[leaf..]);
        Self {
            nodes,
            leaves: leaves.iter(),
            pieces: [].iter(),
        }
    }
}

impl<'a> Iterator for Pieces<'a> {
    type Item = &'a Piece;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(piece) = self.pieces.next() {
                return Some(piece);
            }
            if let Some(leaf) = self.leaves.next() {
                self.pieces = leaf.pieces.iter();
            } else {
                self.leaves = self.nodes.next()?.leaves.iter();
            }
        }
    }
}

pub struct PieceTreeSlice<'a> {
    tree: &'a PieceTreeLite,
    range_chars: Range<usize>,
    pieces: Pieces<'a>,
    current_char: usize,
}

impl PieceTreeLite {
    pub(crate) fn pin_lines(&self, lines: Range<usize>) -> io::Result<super::TextPin> {
        if self.len_chars() == 0 {
            return Ok(super::TextPin::default());
        }
        let mut pin = super::TextPin::default();
        for piece in self.pieces_of_lines(lines) {
            pin.extend(self.storage.pin_span(piece.byte_span(), true)?);
        }
        Ok(pin)
    }
    /// The pieces that are read to find `lines`; the text is not empty.
    pub(super) fn pieces_of_lines(&self, lines: Range<usize>) -> impl Iterator<Item = &Piece> {
        let first = lines.start.min(self.metrics().newlines);
        let last = lines.end.min(self.metrics().newlines);
        let address = self.find_leaf_for_line_index(first);
        let mut line = address.leaf_start_newline;
        Pieces::new(self, address.node_index, address.leaf_index)
            .take_while(move |piece| {
                let within = line <= last;
                line += piece.newline_count;
                within
            })
            .scan(address.leaf_start_newline, move |line, piece| {
                *line += piece.newline_count;
                // Newline-free pieces are skipped by line lookup using metrics.
                Some((piece.newline_count > 0 && *line >= first).then_some(piece))
            })
            .flatten()
    }
    /// The start of the line after the one holding `offset`, or `limit` when no
    /// line ends before it, with the text that was read to find it. Pieces
    /// without a line break are passed over by their counts. For background
    /// scans: what is read does not enter the foreground cache.
    pub(crate) fn try_next_line_start(
        &self,
        offset: usize,
        limit: usize,
    ) -> io::Result<(usize, Option<PieceTreeText<'_>>)> {
        let address = self.find_leaf_for_char_offset(offset);
        let mut position = address.leaf_start_char;
        for piece in Pieces::new(self, address.node_index, address.leaf_index) {
            if position >= limit {
                break;
            }
            let end = position + piece.char_len;
            if end > offset && piece.newline_count > 0 {
                let text = self.storage.try_text_for_span(piece.byte_span(), false)?;
                let from = offset.saturating_sub(position);
                if let Some(chars) = chars_through_line_break(&text, from, piece.is_ascii) {
                    return Ok(((position + from + chars).min(limit), Some(text)));
                }
            }
            position = end;
        }
        Ok((limit, None))
    }
    pub(crate) fn try_line_index_at_offset(&self, offset: usize) -> io::Result<usize> {
        let offset = offset.min(self.len_chars());
        let _pin = self.pin_range(offset..offset)?;
        Ok(self.line_index_at_offset(offset))
    }

    /// [`Self::line_info`] with the text it reads pinned first: an error, not a
    /// panic, when that text is not in memory and cannot be read.
    pub(crate) fn try_line_info(&self, line: usize) -> io::Result<super::PieceTreeLineInfo> {
        let _pin = self.pin_lines(line..line)?;
        Ok(self.line_info(line))
    }

    #[must_use]
    pub fn spans_for_range(&self, range_chars: Range<usize>) -> PieceTreeSlice<'_> {
        let range_chars = self.normalize_char_range(range_chars);
        let address = self.find_leaf_for_char_offset(range_chars.start);
        PieceTreeSlice {
            tree: self,
            range_chars,
            pieces: Pieces::new(self, address.node_index, address.leaf_index),
            current_char: address.leaf_start_char,
        }
    }
}

/// A piece that touches the range of a slice, and the part of it inside.
struct SelectedPiece<'a> {
    piece: &'a Piece,
    char_start: usize,
    local_chars: Range<usize>,
}

impl<'a> SelectedPiece<'a> {
    /// The span of the selected part, from `text`, the text of the whole piece.
    #[inline]
    fn span(self, mut text: PieceTreeText<'a>) -> PieceTreeSpan<'a> {
        let Self {
            piece,
            char_start,
            local_chars: Range { start, end },
        } = self;
        let whole = start == 0 && end == piece.char_len;
        let bytes = if whole {
            0..piece.byte_len
        } else if piece.is_ascii {
            start..end
        } else {
            byte_range_for_char_range(&text, start, end)
        };
        #[cfg(test)]
        let (start_byte, byte_len) = (piece.start_byte + bytes.start, bytes.len());
        if !whole {
            text = text.slice(bytes);
        }
        PieceTreeSpan {
            text,
            char_start: char_start + start,
            char_len: end - start,
            #[cfg(test)]
            byte_span: ByteSpan {
                buffer: piece.buffer,
                start_byte: start_byte as u64,
                byte_len: byte_len as u64,
                char_len: (end - start) as u64,
            },
        }
    }
}

impl<'a> PieceTreeSlice<'a> {
    /// Moves past the next piece that touches the range, whether or not its
    /// text can then be loaded.
    #[inline]
    fn next_piece(&mut self) -> Option<SelectedPiece<'a>> {
        while !self.range_chars.is_empty() && self.current_char < self.range_chars.end {
            let piece = self.pieces.next()?;
            let char_start = self.current_char;
            let char_end = char_start + piece.char_len;
            self.current_char = char_end;
            if char_end > self.range_chars.start {
                return Some(SelectedPiece {
                    piece,
                    char_start,
                    local_chars: self.range_chars.start.saturating_sub(char_start)
                        ..self.range_chars.end.min(char_end) - char_start,
                });
            }
        }
        None
    }
}

impl<'a> Iterator for PieceTreeSlice<'a> {
    type Item = PieceTreeSpan<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        let selected = self.next_piece()?;
        let text = self.tree.piece_text(selected.piece);
        Some(selected.span(text))
    }
}

/// Loads and verifies at most one piece at a time. Background scans do not
/// populate the foreground cache. A failure ends the scan without emitting text.
pub struct TryPieceTreeSlice<'a> {
    inner: PieceTreeSlice<'a>,
    failed: bool,
    retain: bool,
}
impl<'a> Iterator for TryPieceTreeSlice<'a> {
    type Item = io::Result<PieceTreeSpan<'a>>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        let selected = self.inner.next_piece()?;
        let storage = &self.inner.tree.storage;
        match storage.try_text_for_span(selected.piece.byte_span(), self.retain) {
            Ok(text) => Some(Ok(selected.span(text))),
            Err(error) => {
                self.failed = true;
                Some(Err(error))
            }
        }
    }
}
impl PieceTreeLite {
    pub fn try_spans_for_range(&self, range: Range<usize>) -> TryPieceTreeSlice<'_> {
        TryPieceTreeSlice {
            inner: self.spans_for_range(range),
            failed: false,
            retain: false,
        }
    }

    /// [`Self::extract_range`] with an error, not a panic, for text that cannot
    /// be read. One piece at a time is held beside the copy.
    pub(crate) fn try_extract_range(&self, range: Range<usize>) -> io::Result<String> {
        let mut spans = self.try_spans_for_range(range);
        spans.retain = true;
        let mut text = String::new();
        for span in spans {
            text.push_str(&span?.text);
        }
        Ok(text)
    }

    /// The spans of `range`, from text already in memory only: `None` stands
    /// for a span that is not resident, which is neither read nor faulted.
    pub(crate) fn resident_spans(
        &self,
        range: Range<usize>,
    ) -> impl Iterator<Item = Option<PieceTreeSpan<'_>>> {
        let mut spans = self.spans_for_range(range);
        std::iter::from_fn(move || {
            let selected = spans.next_piece()?;
            let text = spans
                .tree
                .storage
                .resident_text_for_span(selected.piece.byte_span());
            Some(text.map(|text| selected.span(text)))
        })
    }

    /// The line holding `offset`, if the text that finding it needs is in
    /// memory; reads and faults nothing otherwise.
    #[must_use]
    pub(crate) fn resident_line_index_at_offset(&self, offset: usize) -> Option<usize> {
        let offset = offset.min(self.len_chars());
        let _pin = self
            .pin_range_with(offset..offset, |span| {
                self.storage
                    .pin_resident_span(span)
                    .ok_or_else(not_resident)
            })
            .ok()?;
        Some(self.line_index_at_offset(offset))
    }

    pub(crate) fn pin_edit_boundaries(&self, range: Range<usize>) -> io::Result<super::TextPin> {
        let mut pin = self.pin_range(range.start..range.start)?;
        if range.start != range.end {
            pin.extend(self.pin_range(range.end..range.end)?);
        }
        Ok(pin)
    }
    pub(crate) fn pin_range(&self, range: Range<usize>) -> io::Result<super::TextPin> {
        self.pin_range_with(range, |span| self.storage.pin_span(span, true))
    }

    /// Pins every piece touching `range` with `pin_span`.
    fn pin_range_with(
        &self,
        range: Range<usize>,
        pin_span: impl Fn(ByteSpan) -> io::Result<super::TextPin>,
    ) -> io::Result<super::TextPin> {
        if range.start > range.end || range.end > self.len_chars() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "pin range outside document",
            ));
        }
        let mut pin = super::TextPin::default();
        for piece in self.pieces_touching(range) {
            pin.extend(pin_span(piece.byte_span())?);
        }
        Ok(pin)
    }

    /// The pieces inside `range` and at its ends.
    pub(super) fn pieces_touching(&self, range: Range<usize>) -> impl Iterator<Item = &Piece> {
        let address = self.find_leaf_for_char_offset(range.start);
        let mut end = address.leaf_start_char;
        Pieces::new(self, address.node_index, address.leaf_index)
            .map_while(move |piece| {
                let start = end;
                end += piece.char_len;
                (start <= range.end).then_some((end >= range.start).then_some(piece))
            })
            .flatten()
    }

    pub(crate) fn prefetch_range(&self, range: Range<usize>) {
        if range.start > range.end || range.end > self.len_chars() {
            return;
        }
        for piece in self.pieces_touching(range) {
            self.storage.prefetch_span(piece.byte_span());
        }
    }

    pub(crate) fn read_fault(&self) -> Option<String> {
        self.storage.read_fault()
    }
    pub(crate) fn pin_history_spans(
        &self,
        spans: impl IntoIterator<Item = ByteSpan>,
    ) -> io::Result<super::TextPin> {
        let mut pin = super::TextPin::default();
        for span in spans {
            pin.extend(self.storage.pin_span(span, true)?);
        }
        Ok(pin)
    }
}

/// Characters from character `from` through the first line break at or after it.
fn chars_through_line_break(text: &str, from: usize, is_ascii: bool) -> Option<usize> {
    let start = if is_ascii {
        from
    } else {
        byte_index_for_char_offset(text, from)
    };
    let rest = &text[start..];
    let bytes = memchr::memchr(b'\n', rest.as_bytes())?;
    Some(if is_ascii {
        bytes + 1
    } else {
        rest[..bytes].chars().count() + 1
    })
}

fn not_resident() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "text is not in memory")
}
