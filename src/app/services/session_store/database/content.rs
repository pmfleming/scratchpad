//! Reference manifests. Body reads/encoding finish before BEGIN IMMEDIATE.
use super::{Database, error, invalid, quarantine::damaged, rows::CheckedRow};
use crate::app::domain::DocumentSnapshot;
use crate::app::domain::buffer::{PieceBuffer, PieceTreeLite, StorageBlock};
use crate::app::services::{
    chunk_store::{ChunkReference, ChunkStoreHandle, Metadata},
    session_store::model::SessionTab,
};
#[cfg(test)]
use std::collections::HashMap;
use std::{collections::HashSet, io, sync::Arc};
use turso::params;

pub(super) type StoredPieceParts = (i64, Vec<u8>, Vec<blake3::Hash>);

#[derive(Clone)]
pub(super) struct TailCheckpoint {
    start: usize,
    len: usize,
    digest: blake3::Hash,
}
impl TailCheckpoint {
    fn of(start: usize, text: &str) -> Self {
        Self {
            start,
            len: text.len(),
            digest: blake3::hash(text.as_bytes()),
        }
    }
    /// Whether `text` at `start` extends the checkpointed tail unchanged.
    fn extended_by(&self, start: usize, text: &str) -> bool {
        start == self.start
            && text.len() >= self.len
            && blake3::hash(&text.as_bytes()[..self.len]) == self.digest
    }
}
/// A stored text block: `(buffer, position, start_byte, chunk_id)`.
type BlockRow = (i64, i64, i64, i64);
/// A tail segment to store: `(start_byte, offset, body, digest)`.
type TailRow = (usize, usize, Vec<u8>, [u8; 32]);
pub(super) struct PreparedContent {
    blocks: Vec<BlockRow>,
    old_blocks: Vec<BlockRow>,
    tail: Option<TailRow>,
    replace_tail: bool,
    pub checkpoint: Option<TailCheckpoint>,
    pieces: Vec<(Vec<u8>, blake3::Hash)>,
    old_pieces: Vec<blake3::Hash>,
    bytes: i64,
}
fn number(value: usize) -> io::Result<i64> {
    i64::try_from(value).map_err(invalid)
}
/// Block rows numbered per buffer. Every body must have committed in this
/// database epoch.
fn block_rows(blocks: Vec<StorageBlock>, store: &ChunkStoreHandle) -> io::Result<Vec<BlockRow>> {
    let mut positions = [0i64; 2];
    let mut rows = Vec::with_capacity(blocks.len());
    for block in blocks {
        let buffer = usize::from(block.buffer == PieceBuffer::Add);
        let reference = block
            .chunk
            .reference()
            .ok_or_else(|| invalid("capture body did not commit"))?;
        if reference.epoch.id != store.epoch().id {
            return Err(invalid("chunk reference belongs to another database epoch"));
        }
        rows.push((
            buffer as i64,
            positions[buffer],
            number(block.start)?,
            reference.id,
        ));
        positions[buffer] += 1;
    }
    Ok(rows)
}
/// Splits a captured tail into the checkpoint to cache, the stored length it
/// extends (if it does), and the segment to write: only the new bytes of an
/// extending tail, or the whole tail, replacing the stored segments.
fn prepare_tail(
    tail: Option<(usize, Arc<String>)>,
    old: Option<&TailCheckpoint>,
) -> (Option<TailCheckpoint>, Option<usize>, Option<TailRow>) {
    let checkpoint = tail
        .as_ref()
        .map(|(start, text)| TailCheckpoint::of(*start, text));
    let append = tail
        .as_ref()
        .zip(old)
        .filter(|((start, text), old)| old.extended_by(*start, text))
        .map(|(_, old)| old.len);
    let row = tail.map(|(start, text)| {
        let offset = append.unwrap_or(0);
        let body = text.as_bytes()[offset..].to_vec();
        let digest = *blake3::hash(&body).as_bytes();
        (start, offset, body, digest)
    });
    (checkpoint, append, row)
}

impl Database {
    pub(super) async fn prepare_content(
        &mut self,
        id: &str,
        tree: &PieceTreeLite,
        capture: crate::app::domain::buffer::StorageCapture,
    ) -> io::Result<PreparedContent> {
        let store = self.chunk_store()?;
        // The actor drains directly: submitting a job to itself would deadlock.
        while capture.blocks.iter().any(|b| b.chunk.reference().is_none()) {
            self.drain_chunk_batch().await?;
        }
        let blocks = block_rows(capture.blocks, &store)?;
        let old_blocks = self.read_block_rows(id).await?;
        self.cache_tail_checkpoint(id).await?;
        let (checkpoint, append, tail) = prepare_tail(capture.tail, self.tail_cache.get(id));
        let old_pieces = self
            .read_piece_parts(id)
            .await?
            .map_or_else(Vec::new, |(_, _, hashes)| hashes);
        let pieces = tree
            .encode_pieces()
            .chunks(65536)
            .map(|part| (part.to_vec(), blake3::hash(part)))
            .collect();
        Ok(PreparedContent {
            blocks,
            old_blocks,
            tail,
            replace_tail: append.is_none(),
            checkpoint,
            pieces,
            old_pieces,
            bytes: number(tree.len_bytes())?,
        })
    }
    async fn read_block_rows(&self, id: &str) -> io::Result<Vec<BlockRow>> {
        self.query_collect("SELECT buffer,position,start_byte,chunk_id FROM document_text WHERE temp_id=? ORDER BY buffer,position",[id],|r|Ok((r.get(0).map_err(error)?,r.get(1).map_err(error)?,r.get(2).map_err(error)?,r.get(3).map_err(error)?))).await
    }
    /// Caches the stored tail's checkpoint unless one is cached already.
    async fn cache_tail_checkpoint(&mut self, id: &str) -> io::Result<()> {
        if !self.tail_cache.contains_key(id)
            && let Some((start, text)) = self.read_tail(id).await?
        {
            self.tail_cache
                .insert(id.to_owned(), TailCheckpoint::of(start, &text));
        }
        Ok(())
    }
    pub(super) async fn write_prepared_content(
        &self,
        id: &str,
        content: &PreparedContent,
    ) -> io::Result<()> {
        self.write_block_rows(id, content).await?;
        self.write_tail_row(id, content).await?;
        self.write_piece_rows(id, content).await
    }
    /// Replaces the block rows after the prefix that is already stored.
    async fn write_block_rows(&self, id: &str, content: &PreparedContent) -> io::Result<()> {
        let common = content
            .blocks
            .iter()
            .zip(&content.old_blocks)
            .take_while(|(a, b)| a == b)
            .count();
        for &(buffer, position, _, _) in &content.old_blocks[common..] {
            self.execute_cached(
                "DELETE FROM document_text WHERE temp_id=? AND buffer=? AND position=?",
                params![id, buffer, position],
            )
            .await?;
        }
        for &(buffer, position, start, chunk) in &content.blocks[common..] {
            self.execute_cached(
                "INSERT INTO document_text VALUES(?,?,?,?,?)",
                params![id, buffer, position, start, chunk],
            )
            .await?;
        }
        Ok(())
    }
    async fn write_tail_row(&self, id: &str, content: &PreparedContent) -> io::Result<()> {
        if content.replace_tail {
            self.execute_cached("DELETE FROM document_tail WHERE temp_id=?", [id])
                .await?;
        }
        if let Some((start, offset, body, digest)) = &content.tail
            && !body.is_empty()
        {
            self.execute_cached(
                "INSERT INTO document_tail VALUES(?,?,?,?,?)",
                params![
                    id,
                    number(*start)?,
                    number(*offset)?,
                    body.as_slice(),
                    digest.as_slice()
                ],
            )
            .await?;
        }
        Ok(())
    }
    /// Writes the changed piece-map parts, the total length, and drops surplus parts.
    async fn write_piece_rows(&self, id: &str, content: &PreparedContent) -> io::Result<()> {
        for (part, (body, digest)) in content.pieces.iter().enumerate() {
            if content.old_pieces.get(part) == Some(digest) {
                continue;
            }
            self.execute_cached("INSERT INTO document_pieces VALUES(?,?,?,?,?) ON CONFLICT(id,part) DO UPDATE SET bytes=excluded.bytes,digest=excluded.digest,body=excluded.body",params![id,number(part)?,if part==0 {content.bytes}else{0},digest.as_bytes().as_slice(),body.as_slice()]).await?;
        }
        // The first part's checksum covers only its body, not the total text length.
        // An edit in a later part can change that length while leaving this body intact.
        self.execute_cached(
            "UPDATE document_pieces SET bytes=? WHERE id=? AND part=0 AND bytes<>?",
            params![content.bytes, id, content.bytes],
        )
        .await?;
        if content.old_pieces.len() > content.pieces.len() {
            self.execute_cached(
                "DELETE FROM document_pieces WHERE id=? AND part>=?",
                params![id, number(content.pieces.len())?],
            )
            .await?;
        }
        Ok(())
    }
    pub(super) async fn read_tail(&self, id: &str) -> io::Result<Option<(usize, String)>> {
        let rows = self.query_collect("SELECT start_byte,offset,body,digest FROM document_tail WHERE temp_id=? ORDER BY offset",[id],|r|Ok((usize::try_from(r.get::<i64>(0).map_err(error)?).map_err(invalid)?,usize::try_from(r.get::<i64>(1).map_err(error)?).map_err(invalid)?,r.get::<Vec<u8>>(2).map_err(error)?,r.get::<Vec<u8>>(3).map_err(error)?))).await?;
        decode_tail(id, rows)
    }
    async fn read_piece_parts(&self, id: &str) -> io::Result<Option<StoredPieceParts>> {
        let rows = self
            .query_collect(
                "SELECT part,bytes,digest,body FROM document_pieces WHERE id=? ORDER BY part",
                [id],
                |r| {
                    Ok((
                        r.get::<i64>(0).map_err(error)?,
                        r.get::<i64>(1).map_err(error)?,
                        r.get::<Vec<u8>>(2).map_err(error)?,
                        r.get::<Vec<u8>>(3).map_err(error)?,
                    ))
                },
            )
            .await?;
        decode_piece_parts(id, rows)
    }
    #[cfg(test)]
    pub(super) async fn read_reference_tree(&self, id: &str) -> io::Result<Option<PieceTreeLite>> {
        let Some((bytes, pieces, _)) = self.read_piece_parts(id).await? else {
            return Ok(None);
        };
        let store = self.chunk_store()?;
        let owner = crate::app::domain::buffer::text_cache::new_owner();
        let blocks = self.query_collect("SELECT t.buffer,t.position,t.start_byte,c.id,c.digest,c.byte_len,c.char_len,c.newline_count,c.is_ascii,c.ends_with_lf FROM document_text t LEFT JOIN chunks c ON c.id=t.chunk_id WHERE t.temp_id=? ORDER BY t.buffer,t.position",[id],|r| {
            decode_storage_block(r, 0, &store, owner)
        }).await.map_err(|e|damaged(id,e))?;
        restore_tree(id, store, bytes, &pieces, blocks, self.read_tail(id).await?).map(Some)
    }
    /// Materialization is reserved for explicit recovery export and test probes.
    #[cfg(test)]
    pub(super) async fn read_all_contents(&self) -> io::Result<HashMap<String, String>> {
        let mut contents = HashMap::new();
        for id in self.string_set("SELECT id FROM document_pieces").await? {
            let tree = self
                .read_reference_tree(&id)
                .await?
                .ok_or_else(|| damaged(&id, "missing text metadata"))?;
            let mut text = String::with_capacity(tree.len_bytes());
            for span in tree.try_spans_for_range(0..tree.len_chars()) {
                text.push_str(&span.map_err(|e| damaged(&id, e))?.text);
            }
            contents.insert(id, text);
        }
        Ok(contents)
    }
    pub(super) async fn validate_tab_text(&self, tabs: &[SessionTab]) -> io::Result<()> {
        if let Some(buffer) = tabs
            .iter()
            .flat_map(|t| &t.buffers)
            .find(|b| self.quarantined.contains_key(&b.temp_id))
        {
            return Err(damaged(
                &buffer.temp_id,
                "original recovery data is protected",
            ));
        }
        let required: Vec<_> = tabs
            .iter()
            .flat_map(|t| &t.buffers)
            .map(|b| b.temp_id.as_str())
            .collect();
        if !required.is_empty() {
            let encoded = serde_json::to_string(&required).map_err(invalid)?;
            let present:HashSet<_>=self.query_collect("SELECT id FROM document_pieces WHERE part=0 AND id IN (SELECT value FROM json_each(?))",[encoded.as_str()],|r|r.get::<String>(0).map_err(error)).await?.into_iter().collect();
            if let Some(id) = required.into_iter().find(|id| !present.contains(*id)) {
                return Err(damaged(id, "required text manifest is missing"));
            }
        }
        Ok(())
    }
    pub(super) async fn write_content(
        &self,
        id: &str,
        snapshot: &DocumentSnapshot,
        _removed: &mut HashSet<Vec<u8>>,
        _profile: &mut super::SessionPersistProfile,
    ) -> io::Result<()> {
        // Save As path release may retain an empty document inside the manifest.
        if snapshot.len_bytes() != 0 {
            return Err(invalid(
                "content must be prepared before the manifest transaction",
            ));
        }
        let pieces = PieceTreeLite::from_string(String::new()).encode_pieces();
        self.execute_cached(
            "INSERT INTO document_pieces VALUES(?,0,0,?,?) ON CONFLICT(id,part) DO NOTHING",
            params![
                id,
                blake3::hash(&pieces).as_bytes().as_slice(),
                pieces.as_slice()
            ],
        )
        .await
    }
}

// Keep batch and single-document recovery validation identical.
pub(super) fn decode_tail(
    id: &str,
    rows: Vec<(usize, usize, Vec<u8>, Vec<u8>)>,
) -> io::Result<Option<(usize, String)>> {
    let mut result = None;
    for (start, offset, body, digest) in rows {
        let (base, text) = result.get_or_insert_with(|| (start, String::new()));
        if start != *base
            || offset != text.len()
            || blake3::hash(&body).as_bytes().as_slice() != digest
            || text.len() + body.len() > 256 * 1024
        {
            return Err(damaged(id, "invalid tail segments"));
        }
        text.push_str(std::str::from_utf8(&body).map_err(|e| damaged(id, e))?);
    }
    Ok(result)
}

pub(super) fn decode_piece_parts(
    id: &str,
    rows: Vec<(i64, i64, Vec<u8>, Vec<u8>)>,
) -> io::Result<Option<StoredPieceParts>> {
    if rows.is_empty() {
        return Ok(None);
    }
    let mut pieces = Vec::new();
    let mut hashes = Vec::new();
    let mut length = 0;
    for (index, (part, bytes, digest, body)) in rows.into_iter().enumerate() {
        let hash = blake3::hash(&body);
        if invalid_piece_part(index, (part, bytes), &digest, &body, &hash)? {
            return Err(damaged(
                id,
                "invalid piece metadata part, length or checksum",
            ));
        }
        if part == 0 {
            length = bytes;
        }
        pieces.extend(body);
        hashes.push(hash);
    }
    Ok(Some((length, pieces, hashes)))
}
/// Whether a stored piece-map part is out of sequence, out of bounds, carries
/// a length other than in part 0, or fails its checksum.
fn invalid_piece_part(
    index: usize,
    (part, bytes): (i64, i64),
    digest: &[u8],
    body: &[u8],
    hash: &blake3::Hash,
) -> io::Result<bool> {
    Ok(part != number(index)?
        || body.len() > 65536
        || body.is_empty()
        || (part > 0 && bytes != 0)
        || bytes < 0
        || hash.as_bytes().as_slice() != digest)
}

/// Decodes `buffer,position,start_byte,chunk id,digest,byte_len,char_len,
/// newline_count,is_ascii,ends_with_lf` from `offset`, reading the chunk id
/// last as before, and only then restores the chunk handle.
pub(super) fn decode_storage_block(
    r: &turso::Row,
    offset: usize,
    store: &crate::app::services::chunk_store::ChunkStoreHandle,
    owner: u64,
) -> io::Result<(i64, StorageBlock)> {
    let mut c = CheckedRow::new(r);
    let add = c.read(|row| match row.get::<i64>(offset)? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(invalid("invalid storage buffer")),
    });
    let position = c.get::<i64>(offset + 1);
    let start = c.index(offset + 2);
    let metadata = Metadata {
        digest: c.read(|row| {
            row.get::<Vec<u8>>(offset + 4)?
                .try_into()
                .map_err(|_| invalid("invalid chunk digest"))
        }),
        byte_len: c.index(offset + 5),
        char_len: c.unsigned(offset + 6),
        newline_count: c.unsigned(offset + 7),
        is_ascii: c.boolean(offset + 8),
        ends_with_lf: c.boolean(offset + 9),
    };
    let id = c.get::<i64>(offset + 3);
    let (add, position, start, metadata, id) = c.finish((add, position, start, metadata, id))?;
    let buffer = if add {
        PieceBuffer::Add
    } else {
        PieceBuffer::Original
    };
    let reference = ChunkReference {
        id,
        metadata,
        epoch: store.epoch(),
    };
    Ok((
        position,
        StorageBlock {
            buffer,
            start,
            chunk: store.restored(reference, owner),
        },
    ))
}

pub(super) fn restore_tree(
    id: &str,
    store: crate::app::services::chunk_store::ChunkStoreHandle,
    bytes: i64,
    pieces: &[u8],
    blocks: Vec<(i64, StorageBlock)>,
    tail: Option<(usize, String)>,
) -> io::Result<PieceTreeLite> {
    let tree = restore_tree_structure(id, store, pieces, blocks, tail)?;
    if number(tree.len_bytes())? != bytes {
        return Err(damaged(id, "piece text length mismatch"));
    }
    Ok(tree)
}

pub(super) fn restore_tree_structure(
    id: &str,
    store: crate::app::services::chunk_store::ChunkStoreHandle,
    pieces: &[u8],
    blocks: Vec<(i64, StorageBlock)>,
    tail: Option<(usize, String)>,
) -> io::Result<PieceTreeLite> {
    let mut positions = [0; 2];
    let blocks = blocks
        .into_iter()
        .map(|(position, block)| {
            let side = usize::from(block.buffer == PieceBuffer::Add);
            if positions[side] != position {
                return Err(damaged(id, "noncontiguous storage positions"));
            }
            positions[side] += 1;
            Ok(block)
        })
        .collect::<io::Result<Vec<_>>>()?;
    let tree = PieceTreeLite::restore_references(store, blocks, tail, pieces)
        .map_err(|e| damaged(id, e))?;
    Ok(tree)
}

#[cfg(test)]
mod tail_tests {
    use super::{TailCheckpoint, prepare_tail};
    use std::sync::Arc;

    #[test]
    fn an_extending_tail_appends_its_new_bytes_and_any_other_tail_replaces() {
        let old = TailCheckpoint::of(4, "abc");
        let tail = |start, text: &str| Some((start, Arc::new(text.to_owned())));
        let (checkpoint, append, row) = prepare_tail(tail(4, "abcdef"), Some(&old));
        assert_eq!(append, Some(3));
        assert_eq!(checkpoint.map(|c| (c.start, c.len)), Some((4, 6)));
        let (start, offset, body, digest) = row.unwrap();
        assert_eq!((start, offset, body.as_slice()), (4, 3, &b"def"[..]));
        assert_eq!(digest, *blake3::hash(b"def").as_bytes());
        for (start, text) in [(4, "abXdef"), (5, "abcdef"), (4, "ab")] {
            let (_, append, row) = prepare_tail(tail(start, text), Some(&old));
            assert_eq!(append, None, "{start} {text}");
            assert_eq!(
                row.map(|row| (row.1, row.2)),
                Some((0, text.as_bytes().to_vec()))
            );
        }
        assert!(matches!(prepare_tail(None, Some(&old)), (None, None, None)));
    }
}
