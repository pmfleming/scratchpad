//! Indexed, bounded manifest reads. Immutable text bodies remain lazy.
use super::content::{
    decode_piece_parts, decode_storage_block, decode_tail, restore_tree, restore_tree_structure,
};
use super::rows::{document_row, group_by_id};
use super::{Database, error, invalid, quarantine::damaged};
use crate::app::domain::buffer::{PieceTreeLite, StorageBlock, text_cache};
use crate::app::services::chunk_store::ChunkStoreHandle;
use std::{collections::HashMap, io};

const PIECES: &str = "SELECT p.id,p.part,p.bytes,p.digest,p.body FROM json_each(?) requested CROSS JOIN document_pieces p ON p.id=CAST(requested.value AS TEXT) ORDER BY p.id,p.part";
const BLOCKS: &str = "SELECT t.temp_id,t.buffer,t.position,t.start_byte,c.id,c.digest,c.byte_len,c.char_len,c.newline_count,c.is_ascii,c.ends_with_lf FROM json_each(?) requested CROSS JOIN document_text t ON t.temp_id=CAST(requested.value AS TEXT) LEFT JOIN chunks c ON c.id=t.chunk_id ORDER BY t.temp_id,t.buffer,t.position";
const TAILS: &str = "SELECT t.temp_id,t.start_byte,t.offset,t.body,t.digest FROM json_each(?) requested CROSS JOIN document_tail t ON t.temp_id=CAST(requested.value AS TEXT) ORDER BY t.temp_id,t.offset";

/// A stored piece-map part: `(part, bytes, digest, body)`.
type PieceRow = (i64, i64, Vec<u8>, Vec<u8>);
/// A stored tail segment: `(start_byte, offset, body, digest)`.
type TailRow = (usize, usize, Vec<u8>, Vec<u8>);

fn index(r: &turso::Row, column: usize) -> io::Result<usize> {
    usize::try_from(r.get::<i64>(column).map_err(error)?).map_err(invalid)
}

fn read_piece_row(r: &turso::Row) -> io::Result<(String, PieceRow)> {
    document_row(r, 0, |r| {
        Ok((
            r.get::<i64>(1).map_err(error)?,
            r.get::<i64>(2).map_err(error)?,
            r.get::<Vec<u8>>(3).map_err(error)?,
            r.get::<Vec<u8>>(4).map_err(error)?,
        ))
    })
}

fn read_tail_row(r: &turso::Row) -> io::Result<(String, TailRow)> {
    document_row(r, 0, |r| {
        Ok((
            index(r, 1)?,
            index(r, 2)?,
            r.get::<Vec<u8>>(3).map_err(error)?,
            r.get::<Vec<u8>>(4).map_err(error)?,
        ))
    })
}

/// A stored text block, restored for the reading owner of its document.
fn read_block_row(
    r: &turso::Row,
    owners: &HashMap<&str, u64>,
    store: &ChunkStoreHandle,
) -> io::Result<(String, (i64, StorageBlock))> {
    let id = r.get::<String>(0).map_err(error)?;
    let owner = *owners
        .get(id.as_str())
        .ok_or_else(|| invalid("unrequested content owner"))?;
    let block = decode_storage_block(r, 1, store, owner).map_err(|e| damaged(&id, e))?;
    Ok((id, block))
}

/// One batch's stored content rows, grouped by document.
struct StoredContent {
    pieces: HashMap<String, Vec<PieceRow>>,
    blocks: HashMap<String, Vec<(i64, StorageBlock)>>,
    tails: HashMap<String, Vec<TailRow>>,
}

impl StoredContent {
    /// Restores one document's tree, or `None` when it has no piece map.
    /// `check_length` also checks the stored total length (normal restore);
    /// recovery checks only the structure.
    fn restore(
        &mut self,
        id: &str,
        store: &ChunkStoreHandle,
        check_length: bool,
    ) -> io::Result<Option<PieceTreeLite>> {
        let Some((bytes, encoded_pieces, _)) =
            decode_piece_parts(id, self.pieces.remove(id).unwrap_or_default())?
        else {
            return Ok(None);
        };
        let tail = decode_tail(id, self.tails.remove(id).unwrap_or_default())?;
        let blocks = self.blocks.remove(id).unwrap_or_default();
        let tree = if check_length {
            restore_tree(id, store.clone(), bytes, &encoded_pieces, blocks, tail)?
        } else {
            restore_tree_structure(id, store.clone(), &encoded_pieces, blocks, tail)?
        };
        Ok(Some(tree))
    }
}

impl Database {
    pub(super) async fn read_reference_trees(
        &self,
        ids: &[String],
    ) -> io::Result<HashMap<String, PieceTreeLite>> {
        self.read_reference_trees_inner(ids, true).await
    }
    pub(super) async fn read_recovery_tree(&self, id: &str) -> io::Result<PieceTreeLite> {
        self.read_reference_trees_inner(&[id.to_owned()], false)
            .await?
            .remove(id)
            .ok_or_else(|| damaged(id, "missing piece metadata"))
    }
    async fn read_reference_trees_inner(
        &self,
        ids: &[String],
        check_length: bool,
    ) -> io::Result<HashMap<String, PieceTreeLite>> {
        let encoded = serde_json::to_string(ids).map_err(invalid)?;
        let store = self.chunk_store()?;
        let owners: HashMap<_, _> = ids
            .iter()
            .map(|id| (id.as_str(), text_cache::new_owner()))
            .collect();
        let pieces = self
            .query_collect(PIECES, [encoded.as_str()], read_piece_row)
            .await?;
        let blocks = self
            .query_collect(BLOCKS, [encoded.as_str()], |r| {
                read_block_row(r, &owners, &store)
            })
            .await?;
        let tails = self
            .query_collect(TAILS, [encoded.as_str()], read_tail_row)
            .await?;
        let mut stored = StoredContent {
            pieces: group_by_id(pieces),
            blocks: group_by_id(blocks),
            tails: group_by_id(tails),
        };
        let mut trees = HashMap::new();
        for id in ids {
            if let Some(tree) = stored.restore(id, &store, check_length)? {
                trees.insert(id.clone(), tree);
            }
        }
        Ok(trees)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn batch_content_queries_seek_document_indexes() {
        futures_lite::future::block_on(async {
            use super::super::test_fixture::{assert_queries_seek_indexes, database};
            let (_root, db) = database().await;
            let queries = [
                ("p", super::PIECES),
                ("t", super::BLOCKS),
                ("t", super::TAILS),
            ];
            assert_queries_seek_indexes(&db, &queries).await;
        });
    }
}
