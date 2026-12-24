//! Shared fixtures for the session database tests.
use super::quarantine::damaged;
use super::{Database, ReadScope, StoredSession, error, invalid};
use crate::app::domain::{BufferState, CharCursor, CursorRange, WorkspaceTab};
use crate::app::domain::{PersistedHistoryEntry, TextDocument};
use crate::app::path_identity::alias_index::ObservedPath;
use crate::app::services::session_store::model::SessionTab;
use crate::app::services::session_store::reopen::StoredFiles;
use crate::app::services::session_store::timeline::TimelineRow;
use crate::app::services::session_store::{CapturedClosedTab, SessionPersistRequest, SessionStore};
use futures_lite::future::block_on;
use std::collections::HashMap;
use std::io;
use std::ops::Range;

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
        let seeks = ["", "COVERING "].map(|kind| format!("SEARCH {table} USING {kind}INDEX"));
        let scans = format!("SCAN {table}");
        assert!(
            details
                .iter()
                .any(|line| seeks.iter().any(|seek| line.starts_with(seek))),
            "{details:?}"
        );
        assert!(
            !details.iter().any(|line| line.starts_with(&scans)),
            "{details:?}"
        );
    }
}

/// The active buffer's document of `tab`, to edit directly.
pub(super) fn doc(tab: &mut WorkspaceTab) -> &mut TextDocument {
    tab.active_buffer_mut().document_mut()
}
/// Replaces chars `range` of `tab`'s active document by `text`, with undo.
pub(super) fn replace(tab: &mut WorkspaceTab, range: Range<usize>, text: &str) {
    doc(tab)
        .replace_char_ranges_with_undo(
            &[(range, text.into())],
            CursorRange::default(),
            CursorRange::default(),
        )
        .unwrap();
}
/// The session tab a production capture of `tabs` holds for tab `index`.
pub(super) fn session_tab(tabs: &[WorkspaceTab], index: usize) -> SessionTab {
    request(tabs).tabs.remove(index).session_tab
}
/// A capture of no open tabs that archives `closed` as closed tabs.
pub(super) fn closing(closed: &[&WorkspaceTab]) -> SessionPersistRequest {
    let mut request = request(&[]);
    for tab in closed {
        request
            .closed_tabs
            .push(CapturedClosedTab::capture(tab, None));
    }
    request
}
/// Closes `db` and opens the database in `root` again, as a restart does.
pub(super) async fn reopen(db: Database, root: &tempfile::TempDir) -> Database {
    drop(db);
    Database::open(root.path()).await.unwrap()
}
/// The rows of `from`: a table, with a `WHERE` clause or not.
pub(super) async fn count(db: &Database, from: &str) -> i64 {
    scalar(db, &format!("SELECT count(*) FROM {from}")).await
}
/// Whether SQL run behind the database's back is refused.
pub(super) async fn refused(db: &Database, sql: &str) -> bool {
    db.conn.execute(sql, ()).await.is_err()
}
/// Runs `sql` with the document id `id` as its one parameter.
pub(super) async fn exec_for(db: &Database, sql: &str, id: &str) {
    db.conn.execute(sql, [id]).await.unwrap();
}
/// The history document of the first buffer of the first tab of `session`.
pub(super) fn first_document_of(mut session: StoredSession) -> TextDocument {
    let mut buffers = session.manifest.tabs.remove(0).buffers;
    buffers.remove(0).history_document.unwrap()
}
/// [`first_document_of`] the committed session.
pub(super) async fn first_document(db: &mut Database) -> TextDocument {
    first_document_of(db.load(ReadScope::All).await.unwrap().unwrap())
}
/// The text of the one document an active-scope load restores.
pub(super) async fn active_text(db: &mut Database) -> String {
    texts(db, ReadScope::Active)
        .await
        .into_values()
        .next()
        .unwrap()
}
/// Writes every sealed chunk still pending in the database's chunk store.
pub(super) async fn drain_chunks(db: &mut Database) {
    let store = db.chunk_store().unwrap();
    while store.pending_bytes() > 0 {
        db.drain_chunk_batch().await.unwrap();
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
    /// Leaves the store as a failure does that it cannot recover from.
    pub(crate) fn block_writes_for_test(&self) {
        let block = |db: &mut super::Database| {
            db.blocked = Some("not enough space for temporary files".into());
            Ok(())
        };
        self.worker().unwrap().call(block).unwrap();
    }
    /// `tab` as a restore shows it before its text is loaded, and what it is
    /// loaded from.
    pub(crate) fn unloaded_for_test(
        tab: &WorkspaceTab,
    ) -> (
        WorkspaceTab,
        crate::app::services::session_store::ColdSessionTab,
    ) {
        use crate::app::services::session_store::{Restorer, cold_tab_from_workspace_tab};
        let unloaded = cold_tab_from_workspace_tab(tab);
        (Restorer::cold_tab_shell(&unloaded), unloaded)
    }
    /// Keeps the thread that writes the store busy until the sender is dropped.
    pub(crate) fn hold_writer_for_test(&self) -> std::sync::mpsc::Sender<()> {
        let (release, released) = std::sync::mpsc::channel::<()>();
        let (started, held) = std::sync::mpsc::channel();
        let store = self.clone();
        std::thread::spawn(move || {
            store.worker()?.call(move |_| {
                started.send(()).map_err(io::Error::other)?;
                let _ = released.recv();
                Ok(())
            })
        });
        held.recv().unwrap();
        release
    }
    pub(crate) fn integer_for_test(&self, sql: &str) -> i64 {
        let sql = sql.to_owned();
        self.worker()
            .unwrap()
            .call(move |db| block_on(db.integer(&sql)))
            .unwrap()
    }
    /// Runs of the statements that begin with `prefix` since the last call.
    pub(crate) fn statement_runs_for_test(&self, prefix: &str) -> usize {
        let prefix = prefix.to_owned();
        self.worker()
            .unwrap()
            .call(move |_| Ok(super::statement_counts::take().starting(&prefix)))
            .unwrap()
    }
    /// Runs SQL on the store's database worker and checkpoints, so the
    /// database file holds the change, as another build would leave it.
    pub(crate) fn exec_and_checkpoint_for_test(&self, sql: &str) {
        let sql = sql.to_owned();
        self.worker()
            .unwrap()
            .call(move |db| {
                block_on(async {
                    db.conn.execute_batch(&sql).await.map_err(super::error)?;
                    db.checkpoint().await
                })
            })
            .unwrap();
    }
    /// The rows of the first timeline page, newest first.
    pub(crate) fn timeline_rows_for_test(&self) -> Vec<TimelineRow> {
        self.timeline_page(None, vec![], String::new())
            .unwrap()
            .rows
    }
    /// Saves a session of no open tabs that archives `closed` as closed
    /// tabs; their reopen tokens.
    pub(crate) fn archive_for_test(&self, closed: &[&WorkspaceTab]) -> Vec<String> {
        let mut request = SessionPersistRequest::capture(&[], 0, 14.0, false);
        for tab in closed {
            request
                .closed_tabs
                .push(CapturedClosedTab::capture(tab, None));
        }
        let tokens = request
            .closed_tabs
            .iter()
            .map(|closed| closed.token.clone())
            .collect();
        self.persist_request(request).unwrap();
        tokens
    }
    /// The active text of the most recently closed tab, read without consuming it.
    pub(crate) fn newest_closed_text(&self) -> String {
        let archive = self.closed_tabs().unwrap().remove(0);
        let tab = self.restore_closed_tab(&archive.token).unwrap();
        tab.active_buffer().text()
    }
}

impl Database {
    /// The tab stored for the file of `key`, found as a batch of opened paths
    /// finds it.
    pub(super) async fn retained_tab_by_path(
        &self,
        key: &crate::app::CanonicalPathKey,
    ) -> io::Result<Option<SessionTab>> {
        let stored = StoredFiles::new(self.stored_paths().await?);
        match stored.find(&ObservedPath::again(key)) {
            Some(stored) => self.retained_tab_at(stored).await,
            None => Ok(None),
        }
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
