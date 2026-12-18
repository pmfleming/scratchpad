//! Shared fixtures for the session database tests.
use super::quarantine::damaged;
use super::{Database, ReadScope, StoredSession, error, invalid};
use crate::app::domain::{BufferState, CharCursor, CursorRange, WorkspaceTab};
use crate::app::domain::{PersistedHistoryEntry, TextDocument};
use crate::app::services::session_store::{SessionPersistRequest, SessionStore};
use futures_lite::future::block_on;
use std::collections::HashMap;
use std::io;

pub(super) fn tab(text: &str) -> WorkspaceTab {
    WorkspaceTab::new(BufferState::new("note".into(), text.into(), None))
}
/// A capture whose history is materialized as rows, so malformed-row tests can alter it.
pub(super) fn request(tabs: &[WorkspaceTab]) -> SessionPersistRequest {
    let mut request = SessionPersistRequest::capture(tabs, 0, 16.0, false);
    for buffer in request
        .tabs
        .iter_mut()
        .flat_map(|tab| &mut tab.session_tab.buffers)
    {
        if let Some(capture) = buffer.history_capture.take() {
            buffer.text_history = (0..capture.len())
                .map(|i| capture.entry(i).unwrap())
                .collect();
        }
    }
    request
}
/// A production capture that keeps history as shared references.
pub(super) fn capture(tabs: &[WorkspaceTab]) -> SessionPersistRequest {
    SessionPersistRequest::capture(tabs, 0, 14.0, false)
}
pub(super) fn insert(tab: &mut WorkspaceTab, at: usize, text: &str) {
    tab.buffers
        .buffer
        .document_mut()
        .replace_char_ranges_with_undo(
            &[(at..at, text.into())],
            CursorRange::one(CharCursor::new(at)),
            CursorRange::one(CharCursor::new(at + text.chars().count())),
        )
        .unwrap();
}
pub(super) async fn database() -> (tempfile::TempDir, Database) {
    let root = tempfile::tempdir().unwrap();
    let db = Database::open(root.path()).await.unwrap();
    (root, db)
}
/// A database holding one committed tab with `text`, plus that tab and its document id.
pub(super) async fn committed(
    text: &str,
) -> (tempfile::TempDir, Database, Vec<WorkspaceTab>, String) {
    let (root, mut db) = database().await;
    let tabs = vec![tab(text)];
    db.persist(request(&tabs), 1).await.unwrap();
    let id = tabs[0].active_buffer().temp_id.clone();
    (root, db, tabs, id)
}
/// Runs SQL that alters or audits stored rows behind the database's back.
pub(super) async fn exec(db: &Database, sql: &str) {
    db.conn.execute_batch(sql).await.unwrap();
}
pub(super) async fn scalar(db: &Database, sql: &str) -> i64 {
    db.integer(sql).await.unwrap()
}
pub(super) async fn blobs(db: &Database, sql: &str) -> Vec<Vec<u8>> {
    db.query_collect(sql, (), |r| r.get::<Vec<u8>>(0).map_err(super::error))
        .await
        .unwrap()
}
/// Loads a committed session and returns each document's text by id.
pub(super) async fn texts(db: &mut Database, scope: ReadScope) -> HashMap<String, String> {
    db.load(scope).await.unwrap().unwrap().text_contents()
}
/// Each batch query must seek its table's index rather than scan the table.
pub(super) async fn assert_queries_seek_indexes(db: &Database, queries: &[(&str, &str)]) {
    for (table, query) in queries {
        let mut rows = db
            .conn
            .query(&format!("EXPLAIN QUERY PLAN {query}"), ())
            .await
            .unwrap();
        let mut details = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            details.push(row.get::<String>(3).unwrap());
        }
        let seeks = format!("SEARCH {table} USING INDEX");
        let scans = format!("SCAN {table}");
        assert!(
            details.iter().any(|line| line.starts_with(&seeks)),
            "{details:?}"
        );
        assert!(
            !details.iter().any(|line| line.starts_with(&scans)),
            "{details:?}"
        );
    }
}

/// Store-level helpers for tests that drive the app against a real session store.
impl SessionStore {
    /// Runs SQL on the store's database worker, behind the store's back.
    pub(crate) fn exec_for_test(&self, sql: &str) {
        let sql = sql.to_owned();
        self.worker()
            .unwrap()
            .call(move |db| block_on(db.conn.execute_batch(&sql)).map_err(super::error))
            .unwrap();
    }
    pub(crate) fn integer_for_test(&self, sql: &str) -> i64 {
        let sql = sql.to_owned();
        self.worker()
            .unwrap()
            .call(move |db| block_on(db.integer(&sql)))
            .unwrap()
    }
    /// The active text of the most recently closed tab, read without consuming it.
    pub(crate) fn newest_closed_text(&self) -> String {
        let archive = self.closed_tabs().unwrap().remove(0);
        let tab = self.restore_closed_tab(&archive.token).unwrap();
        tab.active_buffer().text()
    }
}

impl Database {
    /// Materialization is reserved for explicit recovery export and test probes.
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

    pub(super) async fn read_history_document(&self, id: &str) -> io::Result<Option<TextDocument>> {
        let Some(tree) = self.read_reference_tree(id).await? else {
            return Ok(None);
        };
        if self
            .query_collect(
                "SELECT 1 FROM document_history WHERE temp_id=?",
                [id],
                |r| r.get::<i64>(0).map_err(error),
            )
            .await?
            .len()
            != 1
        {
            return Err(damaged(id, "missing history position"));
        }
        let (now, tip, _, _) = self.read_history_positions(id).await?;
        let entries = self.read_reference_entries(id).await?;
        TextDocument::from_references(tree, entries, now, tip)
            .map(Some)
            .map_err(|e| damaged(id, e))
    }

    pub(super) async fn read_history(&self, id: &str) -> io::Result<Vec<PersistedHistoryEntry>> {
        self.read_history_document(id)
            .await?
            .map_or(Ok(Vec::new()), |d| d.try_exported_history())
    }
}

impl StoredSession {
    pub(crate) fn text_contents(&self) -> HashMap<String, String> {
        self.manifest
            .tabs
            .iter()
            .flat_map(|t| &t.buffers)
            .filter_map(|b| {
                b.history_document
                    .as_ref()
                    .map(|d| (b.temp_id.clone(), d.try_extract_text().unwrap()))
            })
            .collect()
    }
}

pub(super) fn validate(entries: &[PersistedHistoryEntry]) -> io::Result<()> {
    let mut previous = 0;
    for entry in entries {
        if entry.id <= previous
            || i64::try_from(entry.id).is_err()
            || i64::try_from(entry.global_seq).is_err()
            || entry.global_seq == 0
            || !entry.payloads_valid()
        {
            return Err(invalid("invalid exported history payload or sequence"));
        }
        previous = entry.id;
    }
    let current: Vec<_> = entries.iter().filter(|e| e.current).collect();
    let tips: Vec<_> = entries.iter().filter(|e| e.selected_tip).collect();
    if current.len() > 1 || tips.len() > 1 || (!entries.is_empty() && tips.is_empty()) {
        return Err(invalid("invalid history cursor"));
    }
    crate::app::domain::buffer::edit_tree::EditTree::restore(
        entries.iter().map(|e| (e.id, e.parent_id)),
        current.first().map_or(0, |e| e.id),
        tips.first().map_or(0, |e| e.id),
    )
    .ok_or_else(|| invalid("invalid history tree"))?;
    Ok(())
}
