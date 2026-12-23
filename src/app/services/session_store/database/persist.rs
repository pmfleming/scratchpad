use super::history_rows::HistoryRows;
use super::{
    ContentInventory, Database, SessionPersistProfile, error, invalid,
    path_holders::{Claims, PathHolders},
    quarantine::damaged,
};
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::services::session_store::{
    capture::{
        CapturedClosedTab, CapturedSessionBuffer, CapturedSessionTab, SessionPersistRequest,
    },
    model::SessionTab,
    validation,
};
use std::collections::{HashMap, HashSet};
use std::io;
use std::time::Instant;
use turso::params;

struct RecoveryBuffer {
    metadata: super::document_rows::DocumentRow,
    // None means cold or quarantined: preserve the committed history.
    history: Option<HistoryRows>,
    history_fingerprints: Option<std::sync::Arc<[super::history::HistoryFingerprint]>>,
    changed_history: Vec<super::history::PreparedHistoryEntry>,
}

#[derive(Default)]
struct Prepared {
    state: super::layouts::StateRow,
    tabs: Vec<super::layouts::LayoutRow>,
    new_layouts: HashSet<u64>,
    snapshots: Vec<CapturedSessionBuffer>,
    buffers: HashMap<String, RecoveryBuffer>,
    removed_documents: Vec<String>,
    retained_snapshots: Vec<String>,
    activity: Vec<super::super::activity::ActivityEvent>,
    forgotten: Vec<String>,
    full_cleanup: bool,
    closed: Vec<super::closed::ClosedRow>,
    closed_changed: bool,
    old_closed: Vec<super::closed::ClosedRow>,
    contents: HashMap<String, super::content::PreparedContent>,
}
/// Loading previews have no durable identity or content. Captures keep their
/// positions for close operations; the stored session omits them, and the
/// active index moves left past those removed before it.
fn drop_loading_previews(request: &mut SessionPersistRequest) {
    let active = request.active_tab_index;
    let mut position = 0;
    let mut removed_before_active = 0;
    request.tabs.retain(|tab| {
        let keep = !tab.loading_preview_only;
        if !keep && position < active {
            removed_before_active += 1;
        }
        position += 1;
        keep
    });
    request.active_tab_index = active.saturating_sub(removed_before_active);
}
/// The stored session state, with the active index clamped to the stored tabs.
fn state_row(request: &SessionPersistRequest) -> io::Result<super::layouts::StateRow> {
    let tab_count = request.tabs.len();
    Ok(super::layouts::StateRow {
        tab_count,
        active_tab_index: request.active_tab_index.min(tab_count.saturating_sub(1)),
        active_surface: super::document_rows::enum_name(request.active_surface)?,
    })
}
impl Prepared {
    fn new(
        mut request: SessionPersistRequest,
        old_closed: Vec<super::closed::ClosedRow>,
    ) -> io::Result<Self> {
        drop_loading_previews(&mut request);
        let mut prepared = Self {
            state: state_row(&request)?,
            removed_documents: request.removed_documents,
            activity: request.activity,
            forgotten: request.forgotten.into_iter().map(|(id, _)| id).collect(),
            ..Self::default()
        };
        prepared
            .activity
            .retain(|event| !prepared.removed_documents.contains(&event.document));
        let live = prepared.register_live(request.tabs)?;
        prepared.retain_old_closed(&old_closed, &request.closed_tabs, &live);
        prepared.add_new_closed(request.closed_tabs, &live)?;
        prepared.closed_changed = prepared.closed != old_closed;
        prepared.old_closed = old_closed;
        Ok(prepared)
    }
    /// Registers every live tab's buffers and layout, returning the live
    /// document IDs. A live document can never also be removed.
    fn register_live(&mut self, tabs: Vec<CapturedSessionTab>) -> io::Result<HashSet<String>> {
        for tab in tabs {
            let (payload, _) = self.push_tab(tab)?;
            self.tabs.push(payload);
        }
        let live: HashSet<_> = self.buffers.keys().cloned().collect();
        if live.iter().any(|id| self.removed_documents.contains(id)) {
            return Err(invalid("cannot remove open document"));
        }
        Ok(live)
    }
    /// Keeps the committed archives that this request neither replaces, closes
    /// again, nor consumes through a live or removed document.
    fn retain_old_closed(
        &mut self,
        old_closed: &[super::closed::ClosedRow],
        closing: &[CapturedClosedTab],
        live: &HashSet<String>,
    ) {
        let pending: HashSet<_> = closing.iter().map(|c| c.token.as_str()).collect();
        let closing_layouts: HashSet<_> = closing
            .iter()
            .map(|closed| closed.tab.session_tab.layout_id)
            .collect();
        for old in old_closed {
            if !pending.contains(old.token.as_str())
                && !closing_layouts.contains(&old.layout.id)
                && !self.consumes(old, live)
            {
                self.closed.push(super::closed::ClosedRow {
                    token: old.token.clone(),
                    closed_at: old.closed_at,
                    layout: old.layout.clone(),
                    tab: old.tab.clone(),
                });
            }
        }
    }
    /// Whether a live or removed document consumes this committed archive.
    fn consumes(&self, old: &super::closed::ClosedRow, live: &HashSet<String>) -> bool {
        old.tab
            .buffers
            .iter()
            .any(|b| live.contains(&b.temp_id) || self.removed_documents.contains(&b.temp_id))
    }
    /// Archives this request's closes, except those whose documents are still live.
    fn add_new_closed(
        &mut self,
        closing: Vec<CapturedClosedTab>,
        live: &HashSet<String>,
    ) -> io::Result<()> {
        for closed in closing {
            if closed
                .tab
                .session_tab
                .buffers
                .iter()
                .any(|b| live.contains(&b.temp_id))
            {
                continue;
            }
            let (layout, tab) = self.push_tab(closed.tab)?;
            self.closed.push(super::closed::ClosedRow {
                token: closed.token,
                closed_at: closed.closed_at,
                layout,
                tab,
            });
        }
        Ok(())
    }
    fn push_tab(
        &mut self,
        mut tab: CapturedSessionTab,
    ) -> io::Result<(super::layouts::LayoutRow, SessionTab)> {
        validation::validate_tab(&tab.session_tab)?;
        for buffer in &mut tab.session_tab.buffers {
            let history = if tab.preserve_existing {
                buffer.history_capture = None;
                buffer.text_history.clear();
                None
            } else {
                Some(HistoryRows::capture(
                    buffer.history_capture.take(),
                    std::mem::take(&mut buffer.text_history),
                )?)
            };
            let policy = RecoveryBuffer {
                metadata: super::document_rows::DocumentRow::capture(buffer)?,
                changed_history: Vec::new(),
                history_fingerprints: None,
                history,
            };
            if self
                .buffers
                .insert(buffer.temp_id.clone(), policy)
                .is_some()
            {
                return Err(invalid("same document appears in more than one tab"));
            }
        }
        let payload = super::layouts::LayoutRow::capture(&tab.session_tab)?;
        // Supplied snapshots are authoritative, independently of capture policy.
        for snapshot in tab.buffer_snapshots {
            if !self.buffers.contains_key(&snapshot.temp_id) {
                return Err(invalid("saved text has no document info"));
            }
            self.snapshots.push(snapshot);
        }
        Ok((payload, tab.session_tab))
    }
    fn profile(&self) -> SessionPersistProfile {
        SessionPersistProfile {
            manifest_size_bytes: (24
                + self
                    .tabs
                    .iter()
                    .map(super::layouts::LayoutRow::estimated_bytes)
                    .sum::<usize>()) as u64,
            tab_count: self.tabs.len(),
            ..SessionPersistProfile::default()
        }
    }
}

impl Database {
    pub(crate) async fn persist(
        &mut self,
        request: SessionPersistRequest,
        generation: u64,
    ) -> io::Result<SessionPersistProfile> {
        let result = self.persist_inner(request, generation).await;
        if let Some(store) = &self.chunks {
            let health = if let Some(cause) = &self.blocked {
                crate::app::services::chunk_store::Health::Unavailable(cause.clone())
            } else {
                match &result {
                    Ok(_) => crate::app::services::chunk_store::Health::Healthy,
                    Err(cause) => {
                        crate::app::services::chunk_store::Health::Failing(cause.to_string())
                    }
                }
            };
            store.set_health(health);
        }
        result
    }
    async fn persist_inner(
        &mut self,
        mut request: SessionPersistRequest,
        generation: u64,
    ) -> io::Result<SessionPersistProfile> {
        self.ensure_healthy()?;
        if !self.verified {
            self.load(super::ReadScope::Shells).await?;
        }
        if generation < self.latest_request {
            return Ok(SessionPersistProfile::default());
        }
        let start = Instant::now();
        let hashed_before = self.chunk_store()?.hashed_bytes();
        let old_closed = self.prepare_request(&mut request).await?;
        let mut prepared = Prepared::new(request, old_closed)?;
        let mut profile = prepared.profile();
        self.prepare_changes(&mut prepared, &mut profile).await?;
        profile.manifest_serialize_ns = start.elapsed().as_nanos();
        if self.has_changes(&prepared) {
            self.commit_prepared(prepared, &mut profile).await?;
        }
        self.latest_request = generation;
        profile.snapshot_bytes_hashed = self
            .chunk_store()?
            .hashed_bytes()
            .saturating_sub(hashed_before);
        profile.total_ns = start.elapsed().as_nanos();
        Ok(profile)
    }
    /// Reads the committed archives this request affects and freezes quarantined
    /// documents. Returns the archives that the prepared closes replace.
    async fn prepare_request(
        &mut self,
        request: &mut SessionPersistRequest,
    ) -> io::Result<Vec<super::closed::ClosedRow>> {
        let old_closed = self.prepare_closed(request).await.inspect_err(|cause| {
            // Malformed committed archives must never be replaced by a fresh set.
            self.blocked = Some(cause.to_string());
        })?;
        self.freeze_quarantined(request);
        if request
            .removed_documents
            .iter()
            .any(|id| self.quarantined.contains_key(id))
        {
            return Err(invalid("cannot remove a protected document"));
        }
        Ok(old_closed)
    }
    /// Writes and commits one prepared attempt, then publishes its caches.
    async fn commit_prepared(
        &mut self,
        mut prepared: Prepared,
        profile: &mut SessionPersistProfile,
    ) -> io::Result<()> {
        // An attempt owns the inventory until COMMIT. Failure drops it, forcing
        // a conservative reload; no clone or post-commit invariant unwrap.
        let inventory = self
            .inventory
            .take()
            .ok_or_else(|| invalid("session save state missing"))?;
        self.conn
            .execute("BEGIN IMMEDIATE", ())
            .await
            .map_err(error)?;
        let result = self
            .write_prepared(&mut prepared, &inventory, profile)
            .await;
        let commit_start = Instant::now();
        if let Err(cause) = self.finish_transaction(result).await {
            return Err(self.protect_failed_write(cause).await);
        }
        profile.commit_ns = commit_start.elapsed().as_nanos();
        profile.transaction_committed = true;
        profile.manifest_write_ns += profile.commit_ns;
        let connection_changes = self.integer("SELECT total_changes()").await.ok();
        self.accept_prepared(prepared, inventory, connection_changes);
        Ok(())
    }

    async fn prepare_changes(
        &mut self,
        prepared: &mut Prepared,
        profile: &mut SessionPersistProfile,
    ) -> io::Result<()> {
        self.refresh_inventory().await?;
        prepared.full_cleanup = self
            .inventory
            .as_ref()
            .is_some_and(|inventory| inventory.full_cleanup_pending);
        let phase = Instant::now();
        self.prepare_history_changes(prepared).await?;
        profile.history_prepare_ns = phase.elapsed().as_nanos();
        let phase = Instant::now();
        prepared.snapshots.retain(|buffer| {
            self.revisions.get(&buffer.temp_id) != Some(&buffer.snapshot.revision_key())
        });
        let snapshots: HashMap<_, _> = prepared
            .snapshots
            .iter()
            .map(|s| (s.temp_id.as_str(), s))
            .collect();
        let trees = self.changed_content_trees(&prepared.buffers, &snapshots);
        self.prepare_contents(trees, &mut prepared.contents).await?;
        profile.content_prepare_ns = phase.elapsed().as_nanos();
        Ok(())
    }
    /// Live buffers whose stored text must be (re)written, sorted by id, with
    /// the tree to store: the history's tree, or a history-less buffer's snapshot.
    fn changed_content_trees<'a>(
        &self,
        buffers: &'a HashMap<String, RecoveryBuffer>,
        snapshots: &HashMap<&str, &'a CapturedSessionBuffer>,
    ) -> Vec<(&'a String, &'a PieceTreeLite)> {
        let mut trees = Vec::new();
        for (id, buffer) in buffers {
            let Some(history) = &buffer.history else {
                continue;
            };
            let snapshot = snapshots.get(id.as_str()).copied();
            if let Some(tree) = self.changed_tree(id, buffer, history, snapshot) {
                trees.push((id, tree));
            }
        }
        trees.sort_unstable_by(|a, b| a.0.cmp(b.0));
        trees
    }
    /// The tree to store for one live buffer, or `None` when its stored text stands.
    fn changed_tree<'a>(
        &self,
        id: &str,
        buffer: &RecoveryBuffer,
        history: &'a HistoryRows,
        snapshot: Option<&'a CapturedSessionBuffer>,
    ) -> Option<&'a PieceTreeLite> {
        let changed = self.history_cache.get(id) != buffer.history_fingerprints.as_ref();
        if !changed && self.keeps_empty_manifest(id, history, snapshot) {
            return None;
        }
        (changed || snapshot.is_some() || !self.stored_snapshot(id)).then(|| match snapshot {
            Some(captured) if history.len() == 0 => captured.snapshot.piece_tree(),
            _ => history.0.piece_tree(),
        })
    }
    /// Empty text with no undo references has no backing bytes to compare.
    /// Its existing manifest is preserved after reopening.
    fn keeps_empty_manifest(
        &self,
        id: &str,
        history: &HistoryRows,
        snapshot: Option<&CapturedSessionBuffer>,
    ) -> bool {
        history.len() == 0
            && self
                .document_cache
                .get(id)
                .is_some_and(|row| row.text_is_empty)
            && self.stored_snapshot(id)
            && snapshot.is_none_or(|s| s.snapshot.len_bytes() == 0)
    }
    /// Whether the inventory of this save proves that nothing is stored for it.
    pub(super) fn is_new_document(&self, id: &str) -> bool {
        self.inventory
            .as_ref()
            .is_some_and(|inventory| inventory.is_new(id))
    }
    fn stored_snapshot(&self, id: &str) -> bool {
        self.inventory
            .as_ref()
            .is_some_and(|inventory| inventory.snapshots.contains(id))
    }
    /// Queues a bounded group before draining so small documents share body
    /// transactions. Large captures still drain before the next document.
    async fn prepare_contents(
        &mut self,
        trees: Vec<(&String, &PieceTreeLite)>,
        contents: &mut HashMap<String, super::content::PreparedContent>,
    ) -> io::Result<()> {
        let store = self.chunk_store()?;
        let mut trees = trees.into_iter().peekable();
        while trees.peek().is_some() {
            let mut batch = Vec::new();
            for (id, tree) in trees.by_ref() {
                batch.push((id, tree, tree.capture_storage(&store)?));
                if batch.len() >= 64 || store.pending_bytes() >= 1024 * 1024 {
                    break;
                }
            }
            for (id, tree, capture) in batch {
                let content = self.prepare_content(id, tree, capture).await?;
                contents.insert(id.clone(), content);
            }
        }
        Ok(())
    }

    async fn refresh_inventory(&mut self) -> io::Result<()> {
        // The worker owns this connection. Detect writes outside the save path
        // (including fault injection) before trusting its committed-ID inventory.
        let connection_changes = self.integer("SELECT total_changes()").await?;
        if self
            .inventory
            .as_ref()
            .is_some_and(|inventory| inventory.connection_changes != Some(connection_changes))
        {
            self.inventory = None;
            self.tail_cache.clear();
            self.history_cache.clear();
            self.history_inputs.clear();
            self.history_positions.clear();
        }
        if self.inventory.is_none() {
            self.inventory = Some(ContentInventory {
                buffers: self.string_set("SELECT id FROM documents").await?,
                snapshots: self
                    .string_set("SELECT id FROM document_pieces WHERE part=0")
                    .await?,
                full_cleanup_pending: true,
                connection_changes: Some(connection_changes),
            });
        }
        Ok(())
    }

    async fn prepare_history_changes(&mut self, prepared: &mut Prepared) -> io::Result<()> {
        self.prime_document_misses(prepared).await?;
        self.prime_layout_misses(prepared).await?;
        let history_ids = self.history_misses(prepared);
        if let Err(cause) = self.prime_history_caches(&history_ids).await {
            return Err(self.protect_failed_write(cause).await);
        }
        self.drop_quarantined_histories(prepared);
        self.prepare_history_deltas(prepared).await
    }
    /// Caches the committed metadata rows of live documents not yet compared.
    async fn prime_document_misses(&mut self, prepared: &Prepared) -> io::Result<()> {
        let ids: Vec<_> = prepared
            .buffers
            .keys()
            .filter(|id| !self.document_cache.contains_key(*id) && !self.is_new_document(id))
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        let ids = serde_json::to_string(&ids).map_err(invalid)?;
        for row in self
            .query_collect(
                &format!(
                    "SELECT {} FROM documents WHERE id IN (SELECT value FROM json_each(?))",
                    super::document_rows::COLUMNS
                ),
                [ids.as_str()],
                super::document_rows::DocumentRow::read,
            )
            .await?
        {
            self.document_cache.insert(row.id.clone(), row);
        }
        Ok(())
    }
    /// Caches committed layouts not yet compared; layouts not stored are new.
    async fn prime_layout_misses(&mut self, prepared: &mut Prepared) -> io::Result<()> {
        let layout_ids: Vec<_> = prepared
            .tabs
            .iter()
            .chain(prepared.closed.iter().map(|c| &c.layout))
            .map(|l| l.id)
            .filter(|id| !self.layout_cache.contains_key(id))
            .collect();
        prepared.new_layouts = layout_ids.iter().copied().collect();
        if layout_ids.is_empty() {
            return Ok(());
        }
        for (id, tab) in self.read_layouts(&layout_ids).await? {
            prepared.new_layouts.remove(&id);
            self.layout_cache
                .insert(id, super::layouts::LayoutRow::capture(&tab)?);
        }
        Ok(())
    }
    /// Captured histories whose committed fingerprints are not cached yet.
    fn history_misses(&self, prepared: &Prepared) -> Vec<String> {
        prepared
            .buffers
            .iter()
            .filter(|(id, b)| {
                b.history.is_some()
                    && !self.quarantined.contains_key(*id)
                    && !self.history_cache.contains_key(*id)
            })
            .map(|(id, _)| id.clone())
            .collect()
    }
    /// Quarantined documents keep their committed history untouched.
    fn drop_quarantined_histories(&self, prepared: &mut Prepared) {
        for (id, buffer) in &mut prepared.buffers {
            if self.quarantined.contains_key(id) {
                buffer.history = None;
                buffer.history_fingerprints = None;
            }
        }
    }
    /// Fingerprints each captured history and prepares the entries that changed.
    async fn prepare_history_deltas(&mut self, prepared: &mut Prepared) -> io::Result<()> {
        for (id, buffer) in &mut prepared.buffers {
            if let Some(history) = &buffer.history {
                let previous = self.history_inputs.get(id).zip(self.history_cache.get(id));
                let keys = super::history::fingerprints(history, previous);
                if !self.history_positions.contains_key(id) {
                    self.history_positions
                        .insert(id.clone(), self.read_history_positions(id).await?);
                }
                buffer.changed_history = self.prepare_history(id, history, &keys)?;
                buffer.history_fingerprints = Some(keys);
            }
        }
        Ok(())
    }

    fn has_changes(&self, prepared: &Prepared) -> bool {
        prepared.full_cleanup
            || !prepared.activity.is_empty()
            || !prepared.forgotten.is_empty()
            || !prepared.removed_documents.is_empty()
            || prepared.closed_changed
            || !prepared.snapshots.is_empty()
            || self.layout_changed(prepared)
            || prepared
                .buffers
                .iter()
                .any(|(id, buffer)| self.buffer_changed(id, buffer))
    }
    /// Session state, tab order or a live layout differs from the committed one.
    fn layout_changed(&self, prepared: &Prepared) -> bool {
        self.state_cache.as_ref() != Some(&prepared.state)
            || !self
                .tab_cache
                .iter()
                .copied()
                .eq(prepared.tabs.iter().map(|l| l.id))
            || prepared
                .tabs
                .iter()
                .any(|l| self.layout_cache.get(&l.id) != Some(l))
    }
    /// Metadata, history positions or history entries differ from the committed ones.
    fn buffer_changed(&self, id: &str, buffer: &RecoveryBuffer) -> bool {
        self.document_cache.get(id) != Some(&buffer.metadata)
            || buffer
                .history
                .as_ref()
                .is_some_and(|h| self.history_positions.get(id) != Some(&h.positions()))
            || buffer
                .history_fingerprints
                .as_ref()
                .is_some_and(|entries| self.history_cache.get(id) != Some(entries))
    }
    fn accept_prepared(
        &mut self,
        mut prepared: Prepared,
        inventory: ContentInventory,
        connection_changes: Option<i64>,
    ) {
        // Only after COMMIT. A failed attempt must be fully retryable.
        self.accept_inventory(&mut prepared, inventory, connection_changes);
        self.retain_current_buffers(&prepared);
        self.publish_buffer_caches(&mut prepared);
        self.publish_layout_caches(prepared);
    }
    /// Adds the committed documents and contents to the inventory and forgets
    /// every cached value of a removed document.
    fn accept_inventory(
        &mut self,
        prepared: &mut Prepared,
        mut inventory: ContentInventory,
        connection_changes: Option<i64>,
    ) {
        inventory
            .snapshots
            .extend(prepared.contents.keys().cloned());
        inventory.buffers.extend(prepared.buffers.keys().cloned());
        inventory
            .snapshots
            .extend(std::mem::take(&mut prepared.retained_snapshots));
        for id in &prepared.removed_documents {
            inventory.buffers.remove(id);
            inventory.snapshots.remove(id);
            self.revisions.remove(id);
            self.tail_cache.remove(id);
            self.history_cache.remove(id);
            self.history_inputs.remove(id);
            self.history_positions.remove(id);
            self.document_cache.remove(id);
        }
        inventory.full_cleanup_pending = false;
        inventory.connection_changes = connection_changes;
        self.inventory = Some(inventory);
    }
    /// Retention is durable; comparison caches only need the current capture.
    fn retain_current_buffers(&mut self, prepared: &Prepared) {
        self.tail_cache
            .retain(|id, _| prepared.buffers.contains_key(id));
        self.revisions
            .retain(|id, _| prepared.buffers.contains_key(id));
        self.history_cache
            .retain(|id, _| prepared.buffers.contains_key(id));
        self.history_inputs.retain(|id, _| {
            prepared
                .buffers
                .get(id)
                .is_some_and(|b| b.history.is_some())
        });
        self.document_cache
            .retain(|id, _| prepared.buffers.contains_key(id));
    }
    /// Publishes the committed tails, revisions, metadata and histories.
    fn publish_buffer_caches(&mut self, prepared: &mut Prepared) {
        for (id, content) in std::mem::take(&mut prepared.contents) {
            if let Some(checkpoint) = content.checkpoint {
                self.tail_cache.insert(id, checkpoint);
            } else {
                self.tail_cache.remove(&id);
            }
        }
        for (id, buffer) in &prepared.buffers {
            if let Some(history) = &buffer.history {
                self.history_positions
                    .insert(id.clone(), history.positions());
                self.history_inputs
                    .insert(id.clone(), history.0.reference_entries().clone());
            }
        }
        self.revisions.extend(
            std::mem::take(&mut prepared.snapshots)
                .into_iter()
                .map(|b| (b.temp_id, b.snapshot.revision_key())),
        );
        self.document_cache.extend(
            prepared
                .buffers
                .iter()
                .map(|(id, b)| (id.clone(), b.metadata.clone())),
        );
        self.history_cache.extend(
            std::mem::take(&mut prepared.buffers)
                .into_iter()
                .filter_map(|(id, b)| b.history_fingerprints.map(|h| (id, h))),
        );
    }
    /// Publishes the committed session state, tab order and layouts.
    fn publish_layout_caches(&mut self, prepared: Prepared) {
        self.state_cache = Some(prepared.state);
        self.tab_cache = prepared.tabs.iter().map(|l| l.id).collect();
        let retained: HashSet<_> = prepared
            .tabs
            .iter()
            .map(|l| l.id)
            .chain(prepared.closed.iter().map(|c| c.layout.id))
            .collect();
        self.layout_cache.retain(|id, _| retained.contains(id));
        self.layout_cache.extend(
            prepared
                .tabs
                .into_iter()
                .chain(prepared.closed.into_iter().map(|c| c.layout))
                .map(|l| (l.id, l)),
        );
    }

    async fn write_prepared(
        &self,
        prepared: &mut Prepared,
        inventory: &ContentInventory,
        profile: &mut SessionPersistProfile,
    ) -> io::Result<()> {
        let start = Instant::now();
        self.write_buffer_history(prepared, inventory).await?;
        profile.history_write_ns = start.elapsed().as_nanos();
        let content_start = Instant::now();
        self.write_prepared_snapshots(prepared, inventory, profile)
            .await?;
        profile.content_write_ns = content_start.elapsed().as_nanos();
        profile.snapshot_write_ns = start.elapsed().as_nanos();
        let start = Instant::now();
        self.write_prepared_metadata(prepared).await?;
        profile.layout_write_ns = start.elapsed().as_nanos();
        profile.manifest_write_ns = profile.layout_write_ns;
        let start = Instant::now();
        self.delete_stale_content(prepared, inventory).await?;
        self.write_activity(&prepared.activity, &prepared.forgotten)
            .await?;
        profile.stale_cleanup_ns = start.elapsed().as_nanos();
        Ok(())
    }

    async fn write_buffer_history(
        &self,
        prepared: &mut Prepared,
        inventory: &ContentInventory,
    ) -> io::Result<()> {
        let mut buffers: Vec<_> = prepared.buffers.iter().collect();
        buffers.sort_unstable_by(|a, b| a.0.cmp(b.0));
        let changed = self.changed_file_rows(&buffers);
        let claims = Claims::of(&changed);
        let mut holders = if changed.is_empty() || inventory.buffers.is_empty() {
            PathHolders::default()
        } else {
            self.read_path_holders(|id| prepared.buffers.get(id).map(|b| &b.metadata))
                .await?
        };
        // Only documents that are new and share no path with another one can
        // bypass path release and incremental history replacement.
        let (new, others): (Vec<_>, Vec<_>) = buffers.into_iter().partition(|(id, buffer)| {
            !inventory.buffers.contains(*id) && claims.is_uncontested(&buffer.metadata, &holders)
        });
        self.insert_new_documents(&new).await?;
        for (id, buffer) in others {
            let released = self
                .write_document(id, buffer, inventory, &mut holders)
                .await?;
            prepared.retained_snapshots.extend(released);
        }
        Ok(())
    }
    /// The rows of documents with a path that differ from the committed ones.
    fn changed_file_rows<'a>(
        &self,
        buffers: &[(&'a String, &'a RecoveryBuffer)],
    ) -> Vec<&'a super::document_rows::DocumentRow> {
        buffers
            .iter()
            .map(|(_, buffer)| &buffer.metadata)
            .filter(|row| row.path.is_some() && self.document_cache.get(&row.id) != Some(row))
            .collect()
    }
    /// Inserts proven-new documents and their complete histories in bulk.
    async fn insert_new_documents(&self, new: &[(&String, &RecoveryBuffer)]) -> io::Result<()> {
        self.insert_document_rows(&new.iter().map(|(_, b)| &b.metadata).collect::<Vec<_>>())
            .await?;
        self.insert_histories(
            &new.iter()
                .map(|(id, buffer)| super::history::NewHistory {
                    id,
                    rows: buffer.history.as_ref(),
                    entries: &buffer.changed_history,
                })
                .collect::<Vec<_>>(),
        )
        .await
    }
    /// Writes one document's changed metadata and history. A changed path first
    /// releases the retained documents that held it; returns those that got an
    /// empty text.
    async fn write_document(
        &self,
        id: &str,
        buffer: &RecoveryBuffer,
        inventory: &ContentInventory,
        holders: &mut PathHolders,
    ) -> io::Result<Vec<String>> {
        let mut released = Vec::new();
        if self.document_cache.get(id) != Some(&buffer.metadata) {
            released = self
                .release_retained_path(&buffer.metadata, inventory, holders)
                .await?;
            self.write_document_row(&buffer.metadata, inventory.buffers.contains(id))
                .await?;
            self.follow_written_path(&buffer.metadata, holders);
        }
        if let (Some(entries), Some(fingerprints)) = (&buffer.history, &buffer.history_fingerprints)
        {
            self.write_history(id, entries, fingerprints, &buffer.changed_history)
                .await?;
        } else if !inventory.buffers.contains(id) {
            self.execute_cached("INSERT INTO history_nodes VALUES(?,0)", [id])
                .await?;
            self.execute_cached("INSERT INTO document_history VALUES(?,0,0,0,0)", [id])
                .await?;
        }
        Ok(released)
    }

    async fn write_prepared_snapshots(
        &self,
        prepared: &Prepared,
        inventory: &ContentInventory,
        profile: &mut SessionPersistProfile,
    ) -> io::Result<()> {
        let mut contents: Vec<_> = prepared.contents.iter().collect();
        contents.sort_unstable_by(|a, b| a.0.cmp(b.0));
        // A new document that this transaction already released from its path
        // has an empty text, which the text prepared for it replaces.
        let released: HashSet<_> = prepared.retained_snapshots.iter().collect();
        let (new, others): (Vec<_>, Vec<_>) = contents
            .into_iter()
            .partition(|(id, _)| inventory.is_new(id) && !released.contains(id));
        self.insert_new_contents(&new).await?;
        for (id, content) in others {
            self.write_prepared_content(id, content).await?;
        }
        profile.snapshot_bytes_read = 0;
        Ok(())
    }

    async fn write_prepared_metadata(&self, prepared: &Prepared) -> io::Result<()> {
        self.insert_layouts(
            &prepared
                .tabs
                .iter()
                .filter(|row| prepared.new_layouts.contains(&row.id))
                .collect::<Vec<_>>(),
        )
        .await?;
        for layout in prepared
            .tabs
            .iter()
            .filter(|row| !prepared.new_layouts.contains(&row.id))
        {
            self.write_layout(layout).await?;
        }
        let ids: Vec<_> = prepared.tabs.iter().map(|l| l.id).collect();
        if self.tab_cache != ids {
            // Delete positions before inserting: layout_id has a UNIQUE constraint.
            self.execute_cached("DELETE FROM tabs", ()).await?;
            self.insert_rows(
                "INSERT INTO tabs",
                ids.iter().enumerate().map(|(position, id)| {
                    Ok(params![
                        i64::try_from(position).map_err(invalid)?,
                        super::document_rows::signed(*id)?
                    ])
                }),
            )
            .await?;
        }
        if self.state_cache.as_ref() != Some(&prepared.state) {
            self.execute_cached("INSERT INTO session_state VALUES(1,?,?,?) ON CONFLICT(id) DO UPDATE SET tab_count=excluded.tab_count,active_tab_index=excluded.active_tab_index,active_surface=excluded.active_surface", params![i64::try_from(prepared.state.tab_count).map_err(invalid)?,i64::try_from(prepared.state.active_tab_index).map_err(invalid)?,prepared.state.active_surface.as_str()]).await?;
        }
        if prepared.closed_changed {
            self.write_closed(&prepared.closed, &prepared.old_closed)
                .await?;
        }
        self.execute_cached("DELETE FROM layouts WHERE id NOT IN (SELECT layout_id FROM tabs UNION ALL SELECT layout_id FROM closed_tabs)",()).await?;
        Ok(())
    }

    async fn delete_stale_content(
        &self,
        prepared: &Prepared,
        inventory: &ContentInventory,
    ) -> io::Result<()> {
        let written: HashSet<_> = prepared.contents.keys().collect();
        if let Some((id, _)) = prepared.buffers.iter().find(|(id, _buffer)| {
            !inventory.snapshots.contains(*id)
                && !written.contains(id)
                && !self.quarantined.contains_key(*id)
        }) {
            return Err(damaged(id, "will not save: recovery text is missing"));
        }
        for id in &prepared.removed_documents {
            self.execute_cached("DELETE FROM documents WHERE id=?", [id.as_str()])
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{drop_loading_previews, state_row};
    use crate::app::domain::{BufferState, WorkspaceTab};
    use crate::app::services::session_store::SessionPersistRequest;

    #[test]
    fn loading_previews_are_omitted_and_the_active_index_follows_its_tab() {
        let tab = |preview: bool| {
            let mut buffer = BufferState::new("a.txt".into(), "a".into(), None);
            buffer.is_loading_preview = preview;
            WorkspaceTab::new(buffer)
        };
        let tabs = [tab(true), tab(false), tab(true), tab(false)];
        for (active, expected) in [(0, 0), (1, 0), (2, 1), (3, 1), (9, 1)] {
            let mut request = SessionPersistRequest::capture(&tabs, active, 16.0, false);
            drop_loading_previews(&mut request);
            let state = state_row(&request).unwrap();
            assert_eq!((state.tab_count, state.active_tab_index), (2, expected));
        }
        let mut request = SessionPersistRequest::capture(&tabs[..1], 0, 16.0, false);
        drop_loading_previews(&mut request);
        let state = state_row(&request).unwrap();
        assert_eq!((state.tab_count, state.active_tab_index), (0, 0));
    }
}
