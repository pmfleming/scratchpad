//! What a stored text block that cannot be read, or takes long to read, does to
//! its document.
use super::Database;
use super::test_fixture::{database, exec, insert, request, scalar, tab};
use crate::app::domain::buffer::{PieceSource, PieceTreeLite, TextPin};
use crate::app::domain::{BufferState, LineEndingStyle, WorkspaceTab};
use crate::app::services::chunk_store::{ChunkStoreHandle, DiskWait};
use futures_lite::future::block_on;
use std::time::{Duration, Instant};

/// Characters in the second stored block; the damaged one is the first.
const SECOND_BLOCK: std::ops::Range<usize> = 300_000..300_100;

/// A document written in this session and saved with it. None of its stored
/// text is in memory.
struct Stored {
    _root: tempfile::TempDir,
    db: Database,
    store: ChunkStoreHandle,
    tabs: Vec<WorkspaceTab>,
}
impl Stored {
    async fn new() -> Self {
        let (root, mut db) = database().await;
        let store = db.chunk_store().unwrap();
        let mut tabs = vec![tab("")];
        let document = tabs[0].buffers.buffer.document_mut();
        document.bind_store(store.clone()).unwrap();
        // So that a line has 11 characters on Windows too.
        document.set_preferred_line_ending(LineEndingStyle::Lf);
        insert(&mut tabs[0], 0, &"some text.\n".repeat(60_000));
        db.persist(request(&tabs), 1).await.unwrap();
        while store.pending_bytes() > 0 {
            db.drain_chunk_batch().await.unwrap();
        }
        let (memory, share) = (16 * 1024 * 1024, 4 * 1024 * 1024);
        store.set_limits(0, 0);
        store.set_limits(memory, share);
        assert_eq!(scalar(&db, "SELECT count(*) FROM document_text").await, 2);
        Self {
            _root: root,
            db,
            store,
            tabs,
        }
    }
    /// The same, with its first stored block damaged.
    async fn damaged() -> Self {
        let stored = Self::new().await;
        let first = "SELECT chunk_id FROM document_text WHERE buffer=1 AND position=0";
        exec(
            &stored.db,
            &format!("UPDATE chunk_bodies SET body=x'00' WHERE chunk_id=({first})"),
        )
        .await;
        stored
    }
    fn buffer(&self) -> &BufferState {
        self.tabs[0].active_buffer()
    }
    /// The document as it is written, and as another start restores it.
    async fn written_and_restored(&self) -> [PieceTreeLite; 2] {
        let id = self.buffer().temp_id.clone();
        let mut restored = self
            .db
            .read_reference_trees(std::slice::from_ref(&id))
            .await
            .unwrap();
        [
            self.buffer().document().piece_tree().clone(),
            restored.remove(&id).unwrap(),
        ]
    }
    /// Reads ahead of the damaged block, then of the one after it. One thread
    /// does both in turn, so the first is over once the second is in memory.
    fn read_ahead(&self, tree: &PieceTreeLite) {
        self.store.set_limits(0, 0);
        self.store.set_limits(16 * 1024 * 1024, 4 * 1024 * 1024);
        assert_eq!(self.store.cached_bytes(), 0);
        tree.prefetch_range(0..100);
        tree.prefetch_range(SECOND_BLOCK);
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.store.cached_bytes() == 0 {
            assert!(Instant::now() < deadline, "nothing was read ahead");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

#[test]
fn a_failed_read_ahead_leaves_the_document_editable_until_its_text_is_needed() {
    block_on(async {
        let damaged = Stored::damaged().await;
        for mut tree in damaged.written_and_restored().await {
            let reads = damaged.store.epoch().read_count();
            damaged.read_ahead(&tree);
            assert_eq!(damaged.store.epoch().read_count(), reads + 2);
            assert_eq!(tree.read_fault(), None);
            let end = tree.len_chars();
            assert_eq!(tree.insert_with_source(end, "more", PieceSource::Edit), 4);
            // Now the damaged text itself is wanted.
            assert!(tree.pin_range(0..100).is_err());
            assert!(tree.read_fault().is_some());
            let end = tree.len_chars();
            assert_eq!(tree.insert_with_source(end, "more", PieceSource::Edit), 0);
        }
    });
}

#[test]
fn a_restored_document_notices_history_it_cannot_read_and_counts_its_cached_text() {
    block_on(async {
        let damaged = Stored::damaged().await;
        for mut tree in damaged.written_and_restored().await {
            assert_eq!(tree.chunk_cache_bytes().0, 0);
            drop(tree.pin_range(SECOND_BLOCK).unwrap());
            assert!(tree.chunk_cache_bytes().0 > 0);
            let history = tree.reference_spans(0..100).unwrap()[0];
            assert!(tree.visit_history_span(history, |_| Ok(())).is_err());
            assert!(tree.read_fault().is_some());
            let end = tree.len_chars();
            assert_eq!(tree.insert_with_source(end, "more", PieceSource::Edit), 0);
        }
    });
}

/// Waits until the store says it is waiting for the disk.
fn wait_until_shown(store: &ChunkStoreHandle) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while store.disk_wait() != Some(DiskWait::Waiting) {
        assert!(Instant::now() < deadline, "the wait is not shown");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn text_the_disk_takes_long_to_read_is_waited_for_and_shown_as_a_wait() {
    block_on(async {
        let stored = Stored::new().await;
        let store = &stored.store;
        let disk = store.disk_answers_for_test();
        for tree in stored.written_and_restored().await {
            for read_ahead_first in [false, true] {
                store.set_limits(0, 0);
                store.set_limits(16 * 1024 * 1024, 4 * 1024 * 1024);
                let silent = disk.write().unwrap();
                if read_ahead_first {
                    tree.prefetch_range(0..100);
                }
                std::thread::scope(|scope| {
                    let shown = scope.spawn(|| tree.pin_range(0..100).is_ok());
                    // A scan reads with the other reader.
                    let scanned = scope.spawn(|| {
                        let mut spans = tree.try_spans_for_range(SECOND_BLOCK);
                        spans.all(|span| span.is_ok())
                    });
                    wait_until_shown(store);
                    assert!(!shown.is_finished() && !scanned.is_finished());
                    drop(silent);
                    assert!(shown.join().unwrap() && scanned.join().unwrap());
                });
                assert_eq!(tree.read_fault(), None);
                assert!(matches!(store.disk_wait(), Some(DiskWait::Over { .. })));
            }
        }
    });
}

#[test]
fn closing_the_readers_does_not_read_what_is_still_queued() {
    block_on(async {
        let stored = Stored::new().await;
        let tree = stored.buffer().document().piece_tree();
        stored.store.set_bulk_stopped(true);
        let disk = stored.store.disk_answers_for_test();
        let silent = disk.write().unwrap();
        std::thread::scope(|scope| {
            let reads = [0..100, SECOND_BLOCK].map(|range| {
                scope.spawn(move || tree.pin_range(range).map(|_| ()).map_err(|e| e.kind()))
            });
            wait_until_shown(&stored.store);
            let closing = scope.spawn(|| stored.store.close_readers());
            std::thread::sleep(Duration::from_millis(20));
            drop(silent);
            closing.join().unwrap();
            for read in reads {
                assert_eq!(read.join().unwrap(), Err(std::io::ErrorKind::Interrupted));
            }
        });
        assert_eq!(tree.read_fault(), None);
    });
}

#[test]
fn a_match_in_a_damaged_block_has_no_preview_and_cannot_be_copied() {
    use crate::app::domain::CursorRange;
    use crate::app::ui::editor_content::native_editor::selected_text;
    block_on(async {
        let damaged = Stored::damaged().await;
        let buffer = damaged.buffer();
        let (line, column, preview) = buffer.preview_for_match(&SECOND_BLOCK).unwrap();
        assert_eq!(
            (line, column),
            (SECOND_BLOCK.start / 11 + 1, SECOND_BLOCK.start % 11 + 1)
        );
        assert_eq!(preview, "some text.");
        let copied = |start| selected_text(buffer, CursorRange::two(start, start + 4));
        assert_eq!(copied(SECOND_BLOCK.start).unwrap().chars().count(), 4);
        assert!(buffer.preview_for_match(&(5..9)).is_err());
        assert_eq!(copied(5), None);
    });
}

#[test]
fn a_frame_gets_a_text_that_is_larger_than_what_stays_in_memory() {
    block_on(async {
        let stored = Stored::new().await;
        let [tree, _] = stored.written_and_restored().await;
        // Room for one of the two blocks.
        stored.store.set_limits(0, 0);
        stored.store.set_limits(300 * 1024, 300 * 1024);
        stored.store.hurry_frames_for_test();
        let whole = 0..tree.len_chars();
        let mut held = TextPin::default();
        let disk = stored.store.disk_answers_for_test();
        let silent = disk.write().unwrap();
        assert!(!tree.range_ready(whole.clone(), &mut held));
        assert_eq!(tree.shown_line_index(SECOND_BLOCK.start), None);
        drop(silent);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut found = TextPin::default();
            let ready = tree.range_ready(whole.clone(), &mut found);
            held = found;
            if ready {
                break;
            }
            assert!(Instant::now() < deadline, "the text never was complete");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(held.held_bodies(), 2);
        assert_eq!(tree.read_fault(), None);
    });
}
