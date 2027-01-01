//! Reads for the search of closed documents. An error in one of them concerns
//! that document alone: it is not quarantined and never blocks the store.
use super::{Database, error, invalid};
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::path_identity::encoding;
use crate::app::services::session_store::closed_documents::ClosedDocument;
use std::io;
use turso::params;

const LIST: &str = "SELECT d.id,d.name,d.path,h.edited_at,(SELECT max(a.observed_at) FROM activity a WHERE a.document_id=d.id AND a.kind='closed')
 FROM documents d LEFT JOIN document_history h ON h.temp_id=d.id
 WHERE d.text_is_empty=0 AND d.id NOT IN (SELECT value FROM json_each(?1))
 AND (d.path_key IS NULL OR d.path_key NOT IN (SELECT value FROM json_each(?2)))";

impl Database {
    pub(in crate::app::services::session_store) async fn closed_documents(
        &self,
        open_ids: &[String],
        open_places: &Vec<String>,
    ) -> io::Result<Vec<ClosedDocument>> {
        self.ensure_healthy()?;
        let ids = serde_json::to_string(open_ids).map_err(invalid)?;
        let paths = serde_json::to_string(open_places).map_err(invalid)?;
        let mut documents = self
            .query_collect(LIST, params![ids, paths], closed_document)
            .await?;
        documents.sort_by(|a, b| {
            let latest_first = b.closed_at_unix_seconds.cmp(&a.closed_at_unix_seconds);
            latest_first.then_with(|| a.id.cmp(&b.id))
        });
        Ok(documents)
    }

    pub(in crate::app::services::session_store) async fn closed_texts(
        &self,
        ids: &[String],
    ) -> io::Result<Vec<io::Result<Option<PieceTreeLite>>>> {
        self.ensure_healthy()?;
        // One damaged document fails a joint read: then each is read alone.
        if let Ok(mut trees) = self.read_reference_trees(ids).await {
            return Ok(ids.iter().map(|id| Ok(trees.remove(id))).collect());
        }
        let mut texts = Vec::with_capacity(ids.len());
        for id in ids {
            let read = self.read_reference_trees(std::slice::from_ref(id)).await;
            texts.push(read.map(|mut trees| trees.remove(id)));
        }
        Ok(texts)
    }
}

fn closed_document(row: &turso::Row) -> io::Result<ClosedDocument> {
    let path = row.get::<Option<String>>(2).map_err(error)?;
    let edited = row.get::<Option<i64>>(3).map_err(error)?;
    let closed = row.get::<Option<i64>>(4).map_err(error)?;
    Ok(ClosedDocument {
        id: row.get(0).map_err(error)?,
        name: row.get(1).map_err(error)?,
        path: path.as_deref().map(encoding::decode).transpose()?,
        closed_at_unix_seconds: closed.or(edited).unwrap_or(0),
    })
}
