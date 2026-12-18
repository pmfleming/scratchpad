use super::{
    ByteSpan, Piece, PieceBuffer, PieceTreeAnchorState, PieceTreeLite, PieceTreeRuntime,
    PieceTreeStorage, StorageBlock, StorageCapture, build_root_from_pieces, io, slice::Pieces,
};
use crate::app::services::chunk_store::ChunkStoreHandle;

impl PieceTreeLite {
    pub(crate) fn adopt_visible(&mut self, other: &Self) -> io::Result<Vec<ByteSpan>> {
        let pieces = other
            .root
            .nodes
            .iter()
            .flat_map(|node| &node.leaves)
            .flat_map(|leaf| &leaf.pieces)
            .copied()
            .collect::<Vec<_>>();
        let pieces = self.storage.adopt(&other.storage, &pieces)?;
        self.runtime.advance_generation();
        self.root = build_root_from_pieces(pieces);
        self.assign_missing_leaf_ids();
        self.reference_spans(0..self.len_chars())
            .map(super::coalesce_spans)
    }

    pub(crate) fn visit_history_span(
        &self,
        span: ByteSpan,
        visit: impl FnMut(&str) -> io::Result<()>,
    ) -> io::Result<()> {
        self.storage.visit_span(span, visit)
    }

    pub(crate) fn copy_to_store(
        &self,
        copy: &mut crate::app::services::chunk_store::Rebind,
    ) -> io::Result<Self> {
        let mut tree = self.clone_without_anchors();
        tree.storage = self.storage.copy_to_store(copy)?;
        Ok(tree)
    }

    pub(crate) fn reference_spans(
        &self,
        range: std::ops::Range<usize>,
    ) -> io::Result<Vec<ByteSpan>> {
        let address = self.find_leaf_for_char_offset(range.start);
        let mut position = address.leaf_start_char;
        let mut spans = Vec::new();
        for piece in Pieces::new(self, address.node_index, address.leaf_index) {
            let end = position + piece.char_len;
            let lo = range.start.max(position);
            let hi = range.end.min(end);
            if lo < hi {
                spans.push(self.piece_reference_span(piece, lo - position..hi - position)?);
            }
            position = end;
            if position >= range.end {
                break;
            }
        }
        Ok(spans)
    }

    /// The stored bytes behind the piece-relative character range `chars`.
    /// Only a partial non-ASCII piece has to read its text to find them.
    fn piece_reference_span(
        &self,
        piece: &Piece,
        chars: std::ops::Range<usize>,
    ) -> io::Result<ByteSpan> {
        let (offset, byte_len) = if chars == (0..piece.char_len) {
            (0, piece.byte_len)
        } else if piece.is_ascii {
            (chars.start, chars.len())
        } else {
            // Text in memory needs no read and cannot fail: an edit holding a
            // pin gets its spans even if another reader just faulted.
            let text = match self.storage.resident_text_for_span(piece.byte_span()) {
                Some(text) => text,
                None => self.storage.try_text_for_span(piece.byte_span(), false)?,
            };
            let boundary = |n| text.char_indices().nth(n).map_or(text.len(), |(b, _)| b);
            let start = boundary(chars.start);
            (start, boundary(chars.end) - start)
        };
        Ok(ByteSpan {
            buffer: piece.buffer,
            start_byte: (piece.start_byte + offset) as u64,
            byte_len: byte_len as u64,
            char_len: chars.len() as u64,
        })
    }

    pub(crate) fn display_line_count(&self) -> usize {
        if self.len_chars() == 0 {
            return 0;
        }
        let ends = self
            .root
            .nodes
            .iter()
            .rev()
            .flat_map(|n| n.leaves.iter().rev())
            .flat_map(|l| l.pieces.iter().rev())
            .next()
            .is_some_and(|p| p.ends_with_lf);
        self.metrics().newlines + usize::from(!ends)
    }
    pub(crate) fn span_char_len(&self, span: ByteSpan) -> io::Result<u64> {
        self.storage.span_char_len(span)
    }
    pub(crate) fn capture_storage(&self, store: &ChunkStoreHandle) -> io::Result<StorageCapture> {
        self.storage.capture_storage(store)
    }
    pub(crate) fn encode_pieces(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        let (original, add) = self.storage.address_lengths();
        for value in [1, original as u64, add as u64] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for piece in self
            .root
            .nodes
            .iter()
            .flat_map(|n| &n.leaves)
            .flat_map(|l| &l.pieces)
        {
            for value in [
                u64::from(piece.buffer == PieceBuffer::Add),
                piece.start_byte as u64,
                piece.byte_len as u64,
                piece.char_len as u64,
                piece.newline_count as u64,
                u64::from(piece.is_ascii),
                u64::from(piece.ends_with_lf),
            ] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes
    }
    pub(crate) fn restore_references(
        store: ChunkStoreHandle,
        blocks: Vec<StorageBlock>,
        tail: Option<(usize, String)>,
        bytes: &[u8],
    ) -> io::Result<Self> {
        let Some((header, records)) = bytes
            .split_first_chunk::<24>()
            .filter(|(_, records)| records.len().is_multiple_of(56))
        else {
            return Err(io::Error::other("invalid piece metadata length"));
        };
        let [version, original_length, add_length] = le_fields(header)?;
        if version != 1 {
            return Err(io::Error::other("invalid piece metadata version"));
        }
        let storage =
            PieceTreeStorage::restore_storage(store, blocks, tail, original_length, add_length)?;
        let records = records.as_chunks::<56>().0;
        let mut pieces = Vec::with_capacity(records.len());
        for record in records {
            pieces.push(restore_piece(&storage, record)?);
        }
        let mut tree = Self {
            storage,
            root: build_root_from_pieces(pieces),
            runtime: PieceTreeRuntime::default(),
            anchor_state: PieceTreeAnchorState::default(),
        };
        tree.assign_missing_leaf_ids();
        Ok(tree)
    }
    pub(crate) fn retain_reachable_storage(&mut self, spans: &[ByteSpan]) {
        self.storage.retain_reachable(spans);
    }
    pub(crate) fn contains_history_span(&self, span: ByteSpan) -> bool {
        self.storage.contains_span(span)
    }
}

/// The little-endian `u64` fields of `bytes`, each narrowed to `usize`.
#[inline]
fn le_fields<const N: usize, const B: usize>(bytes: &[u8; B]) -> io::Result<[usize; N]> {
    let mut fields = [0; N];
    for (field, chunk) in fields.iter_mut().zip(bytes.as_chunks::<8>().0) {
        *field = usize::try_from(u64::from_le_bytes(*chunk)).map_err(io::Error::other)?;
    }
    Ok(fields)
}

/// One encoded piece, checked against its own metrics and `storage`.
#[inline]
fn restore_piece(storage: &PieceTreeStorage, record: &[u8; 56]) -> io::Result<Piece> {
    let [
        buffer,
        start_byte,
        byte_len,
        char_len,
        newline_count,
        is_ascii,
        ends_with_lf,
    ] = le_fields(record)?;
    let buffer = match buffer {
        0 => PieceBuffer::Original,
        1 => PieceBuffer::Add,
        _ => return Err(io::Error::other("invalid piece buffer")),
    };
    let piece = Piece {
        buffer,
        start_byte,
        byte_len,
        char_len,
        newline_count,
        is_ascii: is_ascii == 1,
        ends_with_lf: ends_with_lf == 1,
    };
    if ends_with_lf > 1
        || is_ascii > 1
        || !consistent_metrics(&piece)
        || !storage.contains_span(piece.byte_span())
    {
        return Err(io::Error::other("invalid piece metrics or storage range"));
    }
    Ok(piece)
}

/// Whether a piece's counts can describe one nonempty run of text.
fn consistent_metrics(piece: &Piece) -> bool {
    piece.char_len > 0
        && piece.char_len <= piece.byte_len
        && piece.newline_count <= piece.char_len
        && (!piece.is_ascii || piece.char_len == piece.byte_len)
}
