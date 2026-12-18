//! The session actor is the only chunk writer. Collection starts with stage-4 roots.
use super::{Database, error, invalid};
use crate::app::services::chunk_store::{
    Chunk, ChunkReference, ChunkStoreHandle, Health, Metadata,
};
use std::{
    io,
    sync::Arc,
    time::{Duration, Instant},
};
use turso::params;
pub(super) const SCHEMA:&str="
CREATE TABLE chunks(id INTEGER PRIMARY KEY,digest BLOB NOT NULL UNIQUE CHECK(length(digest)=32),byte_len INTEGER NOT NULL CHECK(byte_len>=0),char_len INTEGER NOT NULL CHECK(char_len>=0),newline_count INTEGER NOT NULL CHECK(newline_count>=0),is_ascii INTEGER NOT NULL CHECK(is_ascii IN (0,1)),ends_with_lf INTEGER NOT NULL CHECK(ends_with_lf IN (0,1))) STRICT;
CREATE TABLE chunk_bodies(chunk_id INTEGER PRIMARY KEY REFERENCES chunks(id),body BLOB NOT NULL) STRICT;
CREATE INDEX chunk_sizes ON chunks(byte_len,id);";
const MAX_CHUNK_BATCH_BYTES: usize = 1024 * 1024;
const COLLECTION_IDLE_DELAY: Duration = Duration::from_secs(5);
// Scan widely but delete narrowly: rows held only by live handles cost one id
// read each, not one worker loop iteration per four rows.
const COLLECTION_SCAN_LIMIT: usize = 128;
const COLLECTION_DELETE_LIMIT: usize = 4;
/// Picks deletable rows from one ascending scan, stopping at the delete limit.
/// Also returns how many scanned rows were examined, so the cursor never moves
/// past a row that was fetched but not considered.
fn collection_candidates(
    unreferenced: &[i64],
    live: &std::collections::HashSet<i64>,
) -> (Vec<i64>, usize) {
    let mut candidates = Vec::with_capacity(COLLECTION_DELETE_LIMIT);
    for (index, id) in unreferenced.iter().enumerate() {
        if !live.contains(id) {
            candidates.push(*id);
            if candidates.len() == COLLECTION_DELETE_LIMIT {
                return (candidates, index + 1);
            }
        }
    }
    (candidates, unreferenced.len())
}
/// The next pending chunk if it fits the batch's byte cap. The first chunk
/// over the cap returns to the queue and ends the batch.
fn next_within_budget(store: &ChunkStoreHandle, batch_bytes: usize) -> Option<Arc<Chunk>> {
    let next = store.pop_pending()?;
    if batch_bytes + next.len() > MAX_CHUNK_BATCH_BYTES {
        store.retry(vec![next]);
        return None;
    }
    Some(next)
}
/// What a chunk batch attempt leaves to do once FULL synchronous mode was
/// restored, or failed to be.
#[derive(Debug)]
enum BatchOutcome {
    /// Nothing committed: retry the batch. `restore` is the failure to restore FULL.
    Retry {
        cause: io::Error,
        restore: Option<io::Error>,
    },
    /// COMMIT completed but FULL was not restored.
    CommittedWithoutFull(io::Error),
    Committed,
}
impl BatchOutcome {
    fn decide(result: io::Result<()>, full: io::Result<u64>) -> Self {
        match (result, full) {
            (Err(cause), full) => Self::Retry {
                cause,
                restore: full.err(),
            },
            (Ok(()), Err(cause)) => Self::CommittedWithoutFull(cause),
            (Ok(()), Ok(_)) => Self::Committed,
        }
    }
}
/// Committed bodies make their handles evictable.
fn publish_committed(
    store: &ChunkStoreHandle,
    batch: &[Arc<Chunk>],
    references: Vec<ChunkReference>,
) {
    for (chunk, reference) in batch.iter().zip(references) {
        store.committed(chunk, reference);
    }
}
fn warn_overrun(work: &str, store: &ChunkStoreHandle, chunks: usize, start: Instant) {
    if start.elapsed() > Duration::from_millis(50) {
        log::warn!(
            "{work} I/O scheduling overrun: epoch={} chunks={} elapsed_us={}",
            store.epoch().id,
            chunks,
            start.elapsed().as_micros()
        );
    }
}
/// A chunk's stored metrics: written once and compared on a digest hit.
#[derive(PartialEq)]
struct StoredMetrics {
    byte_len: i64,
    char_len: i64,
    newline_count: i64,
    is_ascii: i64,
    ends_with_lf: i64,
}
impl StoredMetrics {
    fn of(metadata: &Metadata) -> io::Result<Self> {
        Ok(Self {
            byte_len: i64::try_from(metadata.byte_len).map_err(invalid)?,
            char_len: super::document_rows::signed(metadata.char_len)?,
            newline_count: super::document_rows::signed(metadata.newline_count)?,
            is_ascii: i64::from(metadata.is_ascii),
            ends_with_lf: i64::from(metadata.ends_with_lf),
        })
    }
    /// Reads `id,byte_len,char_len,newline_count,is_ascii,ends_with_lf`.
    fn read(r: &turso::Row) -> io::Result<(i64, Self)> {
        Ok((
            r.get(0).map_err(error)?,
            Self {
                byte_len: r.get(1).map_err(error)?,
                char_len: r.get(2).map_err(error)?,
                newline_count: r.get(3).map_err(error)?,
                is_ascii: r.get(4).map_err(error)?,
                ends_with_lf: r.get(5).map_err(error)?,
            },
        ))
    }
}
impl Database {
    pub(super) async fn collect_idle_chunk_batch(&mut self, now: Instant) -> io::Result<()> {
        if now < self.collection_after {
            return Ok(());
        }
        if self.collect_chunk_batch().await? {
            // Revisit live-only rows after their handles may have been dropped,
            // even if no further database writes occur.
            self.collection_after = now + COLLECTION_IDLE_DELAY;
        }
        Ok(())
    }
    /// Deletes at most `COLLECTION_DELETE_LIMIT` unreferenced chunks. Returns
    /// true once this batch finished a sweep of every unreferenced row.
    pub(super) async fn collect_chunk_batch(&mut self) -> io::Result<bool> {
        self.ensure_healthy()?;
        let store = self.chunk_store()?;
        let live = store.live_row_ids();
        let unreferenced = self
            .query_collect(
                "SELECT id FROM chunks WHERE id>? AND id NOT IN (SELECT chunk_id FROM document_text) ORDER BY id LIMIT ?",
                params![self.collection_cursor, COLLECTION_SCAN_LIMIT as i64],
                |r| r.get::<i64>(0).map_err(error),
            )
            .await?;
        let (candidates, examined) = collection_candidates(&unreferenced, &live);
        // A short scan that was fully examined reached the end of the table.
        let swept = examined == unreferenced.len() && unreferenced.len() < COLLECTION_SCAN_LIMIT;
        self.collection_cursor = if swept { 0 } else { unreferenced[examined - 1] };
        if candidates.is_empty() {
            return Ok(swept);
        }
        let start = Instant::now();
        let count = candidates.len();
        self.delete_chunks(candidates).await?;
        self.acknowledge_own_changes().await?;
        warn_overrun("chunk collection", &store, count, start);
        Ok(swept)
    }
    async fn delete_chunks(&mut self, candidates: Vec<i64>) -> io::Result<()> {
        self.conn
            .execute("BEGIN IMMEDIATE", ())
            .await
            .map_err(error)?;
        let result = async {
            for id in candidates {
                self.execute_cached("DELETE FROM chunk_bodies WHERE chunk_id=?", [id])
                    .await?;
                self.execute_cached("DELETE FROM chunks WHERE id=?", [id])
                    .await?;
            }
            Ok(())
        }
        .await;
        self.finish_transaction(result).await
    }
    /// Records the change count after this connection's own commit, so that
    /// only writes from elsewhere invalidate the inventory on the next save.
    async fn acknowledge_own_changes(&mut self) -> io::Result<()> {
        let changes = self.integer("SELECT total_changes()").await?;
        if let Some(inventory) = &mut self.inventory {
            inventory.connection_changes = Some(changes);
        }
        Ok(())
    }
    pub(in crate::app::services::session_store) fn chunk_store(
        &self,
    ) -> io::Result<ChunkStoreHandle> {
        self.chunks
            .clone()
            .ok_or_else(|| invalid("chunk readers have not opened"))
    }
    pub(in crate::app::services::session_store) async fn drain_chunk_batch(
        &mut self,
    ) -> io::Result<()> {
        let store = self.chunk_store()?;
        self.ensure_healthy()?;
        let Some(first) = store.pop_pending() else {
            return Ok(());
        };
        let start = Instant::now();
        let mut batch = vec![first];
        let mut references = Vec::new();
        let result = self
            .commit_chunk_batch(&store, start, &mut batch, &mut references)
            .await;
        self.roll_back_unfinished(&result).await;
        let full = self
            .conn
            .execute("PRAGMA synchronous=FULL", ())
            .await
            .map_err(error);
        store.record_batch(start.elapsed());
        match BatchOutcome::decide(result, full) {
            BatchOutcome::Retry { cause, restore } => {
                self.retry_batch(&store, batch, &cause, restore);
                Err(cause)
            }
            BatchOutcome::CommittedWithoutFull(cause) => {
                // COMMIT completed, so handles can safely become evictable even
                // if restoring FULL failed. Block all future manifests first.
                publish_committed(&store, &batch, references);
                self.blocked = Some(cause.to_string());
                store.set_health(Health::Unavailable(cause.to_string()));
                Err(cause)
            }
            BatchOutcome::Committed => {
                publish_committed(&store, &batch, references);
                store.set_health(Health::Healthy);
                self.acknowledge_own_changes().await?;
                warn_overrun("chunk batch", &store, batch.len(), start);
                Ok(())
            }
        }
    }
    /// Writes pending chunks in FIFO order in one transaction, up to the byte
    /// cap or until 4 ms after the first pop. NORMAL is confined to these
    /// immutable body commits; manifest commits remain FULL.
    async fn commit_chunk_batch(
        &mut self,
        store: &ChunkStoreHandle,
        start: Instant,
        batch: &mut Vec<Arc<Chunk>>,
        references: &mut Vec<ChunkReference>,
    ) -> io::Result<()> {
        self.conn
            .execute("PRAGMA synchronous=NORMAL", ())
            .await
            .map_err(error)?;
        self.conn
            .execute("BEGIN IMMEDIATE", ())
            .await
            .map_err(error)?;
        let mut batch_bytes = batch[0].len();
        loop {
            let chunk = &batch[batch.len() - 1];
            references.push(self.write_chunk(chunk, store).await?);
            if batch_bytes >= MAX_CHUNK_BATCH_BYTES || start.elapsed() >= Duration::from_millis(4) {
                break;
            }
            let Some(next) = next_within_budget(store, batch_bytes) else {
                break;
            };
            batch_bytes += next.len();
            batch.push(next);
        }
        self.finish_transaction(Ok(())).await
    }
    /// A batch that failed before finishing may leave its transaction open.
    async fn roll_back_unfinished(&mut self, result: &io::Result<()>) {
        if let Err(cause) = result
            && !self.conn.is_autocommit().unwrap_or(false)
        {
            let _ = self.finish_transaction(Err(error(cause.to_string()))).await;
        }
    }
    /// Requeues an uncommitted batch. A failure to restore FULL blocks the session.
    fn retry_batch(
        &mut self,
        store: &ChunkStoreHandle,
        batch: Vec<Arc<Chunk>>,
        cause: &io::Error,
        restore: Option<io::Error>,
    ) {
        if let Some(restore) = restore {
            self.blocked = Some(restore.to_string());
        }
        store.retry(batch);
        let health = if let Some(blocked) = &self.blocked {
            Health::Unavailable(blocked.clone())
        } else {
            Health::Failing(cause.to_string())
        };
        store.set_health(health);
    }
    async fn write_chunk(
        &self,
        chunk: &Arc<Chunk>,
        store: &ChunkStoreHandle,
    ) -> io::Result<ChunkReference> {
        if let Some(reference) = chunk.reference() {
            return Ok(reference);
        }
        let body = chunk
            .pending_body()
            .ok_or_else(|| invalid("chunk state changed during a single-writer batch"))?;
        store.record_hashed(body.len());
        let metadata = Metadata::measure(&body);
        let metrics = StoredMetrics::of(&metadata)?;
        let inserted=self.execute_count_cached("INSERT INTO chunks(digest,byte_len,char_len,newline_count,is_ascii,ends_with_lf) VALUES(?,?,?,?,?,?) ON CONFLICT(digest) DO NOTHING",params![metadata.digest.as_slice(),metrics.byte_len,metrics.char_len,metrics.newline_count,metrics.is_ascii,metrics.ends_with_lf]).await?;
        let (id, stored) = self
            .query_collect(
                "SELECT id,byte_len,char_len,newline_count,is_ascii,ends_with_lf FROM chunks WHERE digest=?",
                [metadata.digest.as_slice()],
                StoredMetrics::read,
            )
            .await?
            .pop()
            .ok_or_else(|| invalid("missing newly stored chunk"))?;
        if stored != metrics {
            return Err(invalid("chunk digest collision or damaged metadata"));
        }
        if inserted == 0 {
            self.verify_deduplicated_body(id, body.as_bytes()).await?;
        } else {
            self.execute_cached(
                "INSERT INTO chunk_bodies(chunk_id,body) VALUES(?,?)",
                params![id, body.as_bytes()],
            )
            .await?;
        }
        Ok(ChunkReference {
            id,
            metadata,
            epoch: store.epoch(),
        })
    }
    async fn verify_deduplicated_body(&self, id: i64, expected: &[u8]) -> io::Result<()> {
        let body = self
            .query_collect(
                "SELECT body FROM chunk_bodies WHERE chunk_id=?",
                [id],
                |r| r.get::<Vec<u8>>(0).map_err(error),
            )
            .await?
            .pop()
            .ok_or_else(|| invalid("deduplicated chunk body is missing"))?;
        if body != expected {
            return Err(invalid(
                "deduplicated chunk body is corrupt; accepted text retained in RAM",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{DatabaseWorker, ReadScope};
    use super::MAX_CHUNK_BATCH_BYTES;
    use crate::app::services::chunk_store::Health;
    use futures_lite::future::block_on;
    use std::assert_matches;
    use std::sync::Arc;
    use turso::params;

    #[test]
    fn batch_outcome_retries_uncommitted_work_and_publishes_committed_work() {
        use super::BatchOutcome;
        let cause = || std::io::Error::other("injected");
        assert_matches!(
            BatchOutcome::decide(Err(cause()), Ok(0)),
            BatchOutcome::Retry { restore: None, .. }
        );
        assert_matches!(
            BatchOutcome::decide(Err(cause()), Err(cause())),
            BatchOutcome::Retry {
                restore: Some(_),
                ..
            }
        );
        assert_matches!(
            BatchOutcome::decide(Ok(()), Err(cause())),
            BatchOutcome::CommittedWithoutFull(_)
        );
        assert_matches!(BatchOutcome::decide(Ok(()), Ok(0)), BatchOutcome::Committed);
    }

    #[test]
    fn bounded_scan_cache_keeps_viewport_separate_and_eviction_preserves_pins() {
        block_on(async {
            let (_root, mut db) = super::super::test_fixture::database().await;
            let store = db.chunk_store().unwrap();
            store.set_limits(0, 0);
            store.set_scan_limits(8192, 8192);
            let visible = store.seal(Arc::new("a".repeat(4096)), 1);
            let first = store.seal(Arc::new("λ".repeat(2048)), 2);
            let second = store.seal(Arc::new("b".repeat(4096)), 2);
            while store.pending_bytes() > 0 {
                db.drain_chunk_batch().await.unwrap();
            }
            store.set_limits(4096, 4096);
            drop(visible.load(false, true).unwrap());
            drop(first.load(true, false).unwrap());
            let pinned = second.load(true, false).unwrap();
            assert_eq!(store.cached_bytes(), 4096);
            assert_eq!(store.scan_observation().0, 8192);
            let reads = store.epoch().read_count();
            drop(first.load(true, false).unwrap());
            assert_eq!(store.epoch().read_count(), reads);
            store.set_scan_limits(0, 0);
            assert_eq!(store.scan_observation().0, 0);
            assert_eq!(pinned.as_str(), "b".repeat(4096));
            drop(visible.load(false, true).unwrap());
            assert_eq!(store.epoch().read_count(), reads);
            drop(first.load(true, false).unwrap());
            assert_eq!(store.epoch().read_count(), reads + 1);
            assert_eq!(store.cached_bytes(), 4096);
        });
    }

    #[test]
    fn mixed_chunk_batches_preserve_fifo_and_bound_committed_bytes() {
        block_on(async {
            let (_root, mut db) = super::super::test_fixture::database().await;
            let store = db.chunk_store().unwrap();
            let chunks: Vec<_> = (0..20)
                .map(|index| {
                    let size = if index % 3 == 0 { 256 * 1024 } else { 3 * 1024 };
                    store.seal(Arc::new(format!("{index:04}").repeat(size / 4)), index)
                })
                .collect();
            while store.pending_bytes() > 0 {
                let before = store.pending_bytes();
                db.drain_chunk_batch().await.unwrap();
                let committed = before - store.pending_bytes();
                assert!(committed > 0 && committed <= MAX_CHUNK_BATCH_BYTES);
                let first_pending = chunks
                    .iter()
                    .position(|chunk| chunk.reference().is_none())
                    .unwrap_or(chunks.len());
                assert!(
                    chunks[first_pending..]
                        .iter()
                        .all(|chunk| chunk.reference().is_none())
                );
            }
            for (index, chunk) in chunks.iter().enumerate() {
                assert!(
                    chunk
                        .load(false, true)
                        .unwrap()
                        .starts_with(&format!("{index:04}"))
                );
            }
        });
    }

    #[test]
    fn deduplication_never_releases_accepted_ram_against_a_corrupt_body() {
        block_on(async {
            let (_root, mut db) = super::super::test_fixture::database().await;
            let store = db.chunk_store().unwrap();
            store.set_limits(0, 0);
            let text = "accepted λ🦀".repeat(4096);
            let first = store.seal(Arc::new(text.clone()), 1);
            db.drain_chunk_batch().await.unwrap();
            let id = first.reference().unwrap().id;
            db.execute_cached("UPDATE chunk_bodies SET body=x'00' WHERE chunk_id=?", [id])
                .await
                .unwrap();
            let duplicate = store.seal(Arc::new(text.clone()), 2);
            assert!(db.drain_chunk_batch().await.is_err());
            assert!(duplicate.reference().is_none());
            assert_eq!(duplicate.pending_body().unwrap().as_str(), text);
            assert_eq!(duplicate.load(false, true).unwrap().as_str(), text);
            assert_matches!(store.health(), Health::Failing(_));
            db.execute_cached(
                "UPDATE chunk_bodies SET body=? WHERE chunk_id=?",
                params![text.as_bytes(), id],
            )
            .await
            .unwrap();
            db.drain_chunk_batch().await.unwrap();
            assert_eq!(duplicate.reference().unwrap().id, id);
            assert_eq!(store.pending_bytes(), 0);
        });
    }

    #[test]
    fn pending_committed_evicted_and_pinned_chunks_keep_exact_text() {
        let root = tempfile::tempdir().unwrap();
        let worker = DatabaseWorker::open(root.path().into()).unwrap();
        let store = worker.chunk_store();
        store.set_limits(0, 0);
        let text = "λ\r\n🦀".repeat(4096);
        let chunk = store.seal(Arc::new(text.clone()), 1);
        let pin = chunk.load(false, true).unwrap();
        assert_eq!(*pin, text);
        worker
            .call(|db| {
                block_on(async {
                    while db.chunk_store()?.pending_bytes() > 0 {
                        db.drain_chunk_batch().await?;
                    }
                    Ok(())
                })
            })
            .unwrap();
        assert_eq!(store.pending_bytes(), 0);
        assert_eq!(chunk.len(), text.len());
        assert!(!chunk.is_empty());
        assert_eq!(*chunk.load(true, false).unwrap(), text);
        let reference = chunk.reference().unwrap();
        let restored = store.restored(reference.clone(), 2);
        assert_eq!(*restored.load(true, false).unwrap(), text);
        let id = reference.id;
        worker
            .call(move |db| {
                block_on(async {
                    db.execute_cached("UPDATE chunk_bodies SET body=x'00' WHERE chunk_id=?", [id])
                        .await
                })
            })
            .unwrap();
        assert_eq!(
            *chunk.load(false, true).unwrap(),
            text,
            "pin survives eviction and backing damage"
        );
        drop(pin);
        assert!(chunk.load(false, true).is_err());
        // A crash before the first manifest can leave committed body rows only.
        assert!(
            worker
                .call(|db| block_on(db.load(ReadScope::All)))
                .unwrap()
                .is_none()
        );
        drop(restored);
        drop(chunk);
        drop(reference);
        drop(store);
        drop(worker);
        let worker = DatabaseWorker::open(root.path().into()).unwrap();
        assert!(
            worker
                .call(|db| block_on(db.load(ReadScope::Shells)))
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn failed_chunk_transaction_retains_ram_restores_full_and_retries_idempotently() {
        let root = tempfile::tempdir().unwrap();
        let worker = DatabaseWorker::open(root.path().into()).unwrap();
        worker.call(|db|block_on(db.execute_cached("CREATE TRIGGER fail_body BEFORE INSERT ON chunk_bodies BEGIN SELECT RAISE(ABORT,'injected full disk'); END",()))).unwrap();
        let store = worker.chunk_store();
        let chunk = store.seal(Arc::new("accepted λ".repeat(4096)), 1);
        assert!(worker.call(|db| block_on(db.drain_chunk_batch())).is_err());
        assert!(chunk.reference().is_none());
        assert_eq!(
            chunk.pending_body().unwrap().as_str(),
            "accepted λ".repeat(4096)
        );
        assert_matches!(store.health(), Health::Failing(_));
        worker
            .call(|db| {
                block_on(async {
                    assert_eq!(db.integer("PRAGMA synchronous").await?, 2);
                    assert_eq!(db.integer("SELECT count(*) FROM chunks").await?, 0);
                    db.execute_cached("DROP TRIGGER fail_body", ()).await?;
                    db.drain_chunk_batch().await
                })
            })
            .unwrap();
        assert_matches!(store.health(), Health::Healthy);
        assert_eq!(store.pending_bytes(), 0);
        let duplicate = store.seal(Arc::new("accepted λ".repeat(4096)), 2);
        worker.call(|db| block_on(db.drain_chunk_batch())).unwrap();
        assert_eq!(
            chunk.reference().unwrap().id,
            duplicate.reference().unwrap().id
        );
        store.wait_for_capacity().unwrap();
    }
    #[test]
    fn reused_reader_statement_recovers_from_missing_rows_and_rebinds() {
        let root = tempfile::tempdir().unwrap();
        let worker = DatabaseWorker::open(root.path().into()).unwrap();
        let store = worker.chunk_store();
        store.set_limits(0, 0);
        let first = store.seal(Arc::new("first λ".into()), 1);
        let second = store.seal(Arc::new("second 東京".into()), 2);
        worker.call(|db| block_on(db.drain_chunk_batch())).unwrap();
        let mut missing = first.reference().unwrap();
        missing.id = i64::MAX;
        assert!(store.restored(missing, 3).load(false, false).is_err());
        for (chunk, expected) in [
            (&first, "first λ"),
            (&second, "second 東京"),
            (&first, "first λ"),
        ] {
            assert_eq!(
                *store
                    .restored(chunk.reference().unwrap(), 4)
                    .load(false, false)
                    .unwrap(),
                expected
            );
        }
        let before = store.epoch().foreground_physical_read_bytes();
        assert_eq!(
            *store
                .restored(second.reference().unwrap(), 5)
                .load(true, false)
                .unwrap(),
            "second 東京"
        );
        assert_eq!(
            store.epoch().foreground_physical_read_bytes(),
            before,
            "background I/O must not alter the foreground reader's counters"
        );
    }

    #[test]
    fn a_reader_panic_is_an_error_and_background_reads_still_work() {
        let root = tempfile::tempdir().unwrap();
        let worker = DatabaseWorker::open(root.path().into()).unwrap();
        let store = worker.chunk_store();
        store.set_limits(0, 0);
        let chunk = store.seal(Arc::new("exact Unicode λ".into()), 1);
        worker.call(|db| block_on(db.drain_chunk_batch())).unwrap();
        let cold = store.restored(chunk.reference().unwrap(), 2);
        store.epoch().panic_foreground_for_test();
        assert!(cold.load(false, false).is_err());
        assert_eq!(*cold.load(true, false).unwrap(), "exact Unicode λ");
        assert!(!worker.writes_blocked());
    }
}
