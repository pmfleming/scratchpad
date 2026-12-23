//! Reference manifests. Body reads/encoding finish before BEGIN IMMEDIATE.
use super::{Database, error, invalid, quarantine::damaged, rows::CheckedRow};
use crate::app::domain::DocumentSnapshot;
use crate::app::domain::buffer::{PieceBuffer, PieceTreeLite, StorageBlock};
use crate::app::services::{
    chunk_store::{ChunkReference, ChunkStoreHandle, Metadata},
    session_store::model::SessionTab,
};
use std::{collections::HashSet, io, sync::Arc};
use turso::params;

// Cast as in `history.rs`: otherwise loading one document reads every document.
const FIRST_PIECES: &str = "SELECT document_pieces.id FROM json_each(?) AS requested CROSS JOIN document_pieces ON document_pieces.id=CAST(requested.value AS TEXT) AND document_pieces.part=0";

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
/// What the last save left of a document, which the next one builds on. A new
/// document has none of it.
#[derive(Default)]
struct StoredContent {
    blocks: Vec<BlockRow>,
    tail: Option<TailCheckpoint>,
    pieces: Vec<blake3::Hash>,
}
pub(super) struct PreparedContent {
    blocks: Vec<BlockRow>,
    old_blocks: Vec<BlockRow>,
    tail: Option<TailRow>,
    replace_tail: bool,
    pub(crate) checkpoint: Option<TailCheckpoint>,
    pieces: Vec<(Vec<u8>, blake3::Hash)>,
    old_pieces: Vec<blake3::Hash>,
    bytes: i64,
}
/// The five values of a row of text; every such table has five columns.
type ContentValues = [Result<turso::Value, turso::Error>; 5];

/// The tail segment to insert, unless there is none or it adds no bytes.
fn tail_values(id: &str, content: &PreparedContent) -> Option<io::Result<ContentValues>> {
    let (start, offset, body, digest) = content.tail.as_ref()?;
    let values = || {
        Ok(params![
            id,
            number(*start)?,
            number(*offset)?,
            body.as_slice(),
            digest.as_slice()
        ])
    };
    (!body.is_empty()).then(values)
}
/// One part of the piece map. The first carries the length of the text.
fn piece_values(id: &str, content: &PreparedContent, part: usize) -> io::Result<ContentValues> {
    let (body, digest) = &content.pieces[part];
    Ok(params![
        id,
        number(part)?,
        if part == 0 { content.bytes } else { 0 },
        digest.as_bytes().as_slice(),
        body.as_slice()
    ])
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
            .ok_or_else(|| invalid("document text did not save"))?;
        if reference.epoch.id != store.epoch().id {
            return Err(invalid("text data belongs to another session"));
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
        let old = if self.is_new_document(id) {
            StoredContent::default()
        } else {
            self.read_stored_content(id).await?
        };
        let (checkpoint, append, tail) = prepare_tail(capture.tail, old.tail.as_ref());
        let pieces = tree
            .encode_pieces()
            .chunks(65536)
            .map(|part| (part.to_vec(), blake3::hash(part)))
            .collect();
        Ok(PreparedContent {
            blocks,
            old_blocks: old.blocks,
            tail,
            replace_tail: append.is_none(),
            checkpoint,
            pieces,
            old_pieces: old.pieces,
            bytes: number(tree.len_bytes())?,
        })
    }
    async fn read_stored_content(&mut self, id: &str) -> io::Result<StoredContent> {
        let blocks = self.read_block_rows(id).await?;
        self.cache_tail_checkpoint(id).await?;
        let parts = self.read_piece_parts(id).await?;
        Ok(StoredContent {
            blocks,
            tail: self.tail_cache.get(id).cloned(),
            pieces: parts.map_or_else(Vec::new, |(_, _, hashes)| hashes),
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
    /// Inserts the contents of documents that have no rows of text yet.
    pub(super) async fn insert_new_contents(
        &self,
        contents: &[(&String, &PreparedContent)],
    ) -> io::Result<()> {
        self.insert_rows(
            "INSERT INTO document_text",
            contents.iter().flat_map(|(id, content)| {
                let row = |&(buffer, position, start, chunk): &BlockRow| {
                    Ok(params![id.as_str(), buffer, position, start, chunk])
                };
                content.blocks.iter().map(row)
            }),
        )
        .await?;
        self.insert_rows(
            "INSERT INTO document_tail",
            contents
                .iter()
                .filter_map(|(id, content)| tail_values(id, content)),
        )
        .await?;
        self.insert_rows(
            "INSERT INTO document_pieces",
            contents.iter().flat_map(|(id, content)| {
                let row = |part| piece_values(id, content, part);
                (0..content.pieces.len()).map(row)
            }),
        )
        .await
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
        if let Some(values) = tail_values(id, content) {
            self.execute_cached("INSERT INTO document_tail VALUES(?,?,?,?,?)", values?)
                .await?;
        }
        Ok(())
    }
    /// Writes the changed piece-map parts, the total length, and drops surplus parts.
    async fn write_piece_rows(&self, id: &str, content: &PreparedContent) -> io::Result<()> {
        for (part, (_, digest)) in content.pieces.iter().enumerate() {
            if content.old_pieces.get(part) == Some(digest) {
                continue;
            }
            self.execute_cached("INSERT INTO document_pieces VALUES(?,?,?,?,?) ON CONFLICT(id,part) DO UPDATE SET bytes=excluded.bytes,digest=excluded.digest,body=excluded.body",piece_values(id, content, part)?).await?;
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
            let present: HashSet<_> = self
                .query_collect(FIRST_PIECES, [encoded.as_str()], |r| {
                    r.get::<String>(0).map_err(error)
                })
                .await?
                .into_iter()
                .collect();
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
            return Err(invalid("text was not prepared before saving session"));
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
        _ => Err(invalid("invalid text section")),
    });
    let position = c.get::<i64>(offset + 1);
    let start = c.index(offset + 2);
    let metadata = Metadata {
        digest: c.read(|row| {
            row.get::<Vec<u8>>(offset + 4)?
                .try_into()
                .map_err(|_| invalid("bad text checksum"))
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
mod plan_tests {
    #[test]
    fn the_check_for_stored_text_seeks_the_document_index() {
        futures_lite::future::block_on(async {
            use super::super::test_fixture::{assert_queries_seek_indexes, database};
            let (_root, db) = database().await;
            assert_queries_seek_indexes(&db, &[("document_pieces", super::FIRST_PIECES)]).await;
        });
    }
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
