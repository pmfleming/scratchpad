//! What the first save of a document asks and writes.
use super::{
    ContentInventory, Database, ReadScope, statement_counts,
    test_fixture::{capture, count, database, doc, exec, exec_for, insert, reopen, tab, texts},
};
use crate::app::domain::{CursorRange, WorkspaceTab};
use futures_lite::future::block_on;
use std::collections::HashMap;

/// The questions about what is stored for one document.
const READS: [&str; 6] = [
    "SELECT buffer,position,start_byte,chunk_id FROM document_text",
    "SELECT start_byte,offset,body,digest FROM document_tail",
    "SELECT part,bytes,digest,body FROM document_pieces",
    "SELECT now_id,tip_id,edited_at,edit_seq FROM document_history",
    "SELECT d.id,h.now_id",
    "SELECT id,buffer_id,name,path",
];

fn id_of(tab: &WorkspaceTab) -> String {
    tab.active_buffer().temp_id.clone()
}

/// Documents of every stored shape: no text, one block, typed text that is
/// still in the tail, several blocks with a tail, and a piece map of several
/// parts.
fn every_shape() -> Vec<WorkspaceTab> {
    let mut typed = tab("start ");
    insert(&mut typed, 6, "typed λ");
    let mut blocks = tab(&"0123456789 λ\n".repeat(60_000));
    insert(&mut blocks, 5, "typed into blocks");
    let mut full_tail = tab("");
    insert(&mut full_tail, 0, &"t".repeat(200 * 1024));
    let mut pieces = tab(&"line of text\n".repeat(1_500));
    let changes: Vec<_> = (0..1_500)
        .rev()
        .map(|line| (line * 13..line * 13 + 1, "L".into()))
        .collect();
    doc(&mut pieces)
        .replace_char_ranges_with_undo(&changes, CursorRange::default(), CursorRange::default())
        .unwrap();
    vec![tab(""), tab("short λ"), typed, blocks, full_tail, pieces]
}

fn live_texts(tabs: &[WorkspaceTab]) -> HashMap<String, String> {
    let text = |tab: &WorkspaceTab| (id_of(tab), tab.active_buffer().text());
    tabs.iter().map(text).collect()
}

/// Every text and history is stored as it is in `tabs`.
async fn assert_stored(db: &mut Database, tabs: &[WorkspaceTab]) {
    assert_eq!(texts(db, ReadScope::All).await, live_texts(tabs));
    for tab in tabs {
        let history = tab.active_buffer().document().exported_history();
        assert_eq!(db.read_history(&id_of(tab)).await.unwrap(), history);
    }
}

#[test]
fn the_first_save_of_every_shape_survives_edits_and_restarts() {
    block_on(async {
        let (root, mut db) = database().await;
        let mut tabs = every_shape();
        db.persist(capture(&tabs), 1).await.unwrap();
        assert!(count(&db, "document_pieces WHERE part=2").await > 0);
        assert!(count(&db, "document_text WHERE position=2").await > 0);
        assert_stored(&mut db, &tabs).await;
        for tab in &mut tabs {
            insert(tab, 0, "second save ");
        }
        db.persist(capture(&tabs), 2).await.unwrap();
        let mut db = reopen(db, &root).await;
        assert_stored(&mut db, &tabs).await;
        for tab in &mut tabs {
            insert(tab, 3, "third");
        }
        // The same documents beside new ones.
        tabs.extend(every_shape());
        db.persist(capture(&tabs), 1).await.unwrap();
        let mut db = reopen(db, &root).await;
        assert_stored(&mut db, &tabs).await;
    });
}

#[test]
fn a_new_document_is_not_asked_about() {
    block_on(async {
        for documents in [10, 40] {
            let (_root, mut db) = database().await;
            let mut tabs: Vec<_> = (0..documents).map(|n| tab(&format!("text {n}"))).collect();
            let mut asked = async |tabs: &[WorkspaceTab], generation| {
                let save = capture(tabs);
                statement_counts::take();
                db.persist(save, generation).await.unwrap();
                let run = statement_counts::take();
                println!("{documents}: {} statements", run.total());
                READS.map(|read| run.starting(read))
            };
            assert_eq!(asked(&tabs, 1).await, [0; 6]);
            // One that is stored is asked about, a new one beside it is not.
            insert(&mut tabs[0], 0, "typed ");
            tabs.push(tab("new"));
            assert_eq!(asked(&tabs, 2).await, [1, 1, 1, 0, 0, 0]);
        }
    });
}

/// A document row without a first piece, or the other way round, can still
/// have rows of text that an insert would collide with.
#[test]
fn only_a_document_without_any_row_is_new() {
    let ids = |ids: &[&str]| ids.iter().map(ToString::to_string).collect();
    let inventory = ContentInventory {
        buffers: ids(&["whole", "without text"]),
        snapshots: ids(&["whole", "without row"]),
        ..Default::default()
    };
    let new = ["whole", "without text", "without row", "unknown"].map(|id| inventory.is_new(id));
    assert_eq!(new, [false, false, false, true]);
}

#[test]
fn a_document_that_lost_its_first_piece_is_saved_over_what_is_left() {
    block_on(async {
        let (root, mut db) = database().await;
        let mut tabs = every_shape();
        db.persist(capture(&tabs), 1).await.unwrap();
        for tab in &mut tabs {
            exec_for(
                &db,
                "DELETE FROM document_pieces WHERE id=? AND part=0",
                &id_of(tab),
            )
            .await;
            insert(tab, 0, "after the damage ");
        }
        // The piece maps of several parts now begin with part 1, which is
        // damage a save reports and does not write over.
        let several = tabs.pop().unwrap();
        db.persist(capture(&tabs), 2).await.unwrap();
        let mut db = reopen(db, &root).await;
        assert_stored(&mut db, &tabs).await;
        tabs.push(several);
        assert!(db.persist(capture(&tabs), 1).await.is_err());
    });
}

#[test]
fn a_refused_first_save_leaves_nothing_and_the_next_one_stores_all() {
    block_on(async {
        for table in ["document_text", "document_tail", "document_pieces", "tabs"] {
            let (root, mut db) = database().await;
            let tabs = every_shape();
            exec(&db, &format!("CREATE TRIGGER refuse BEFORE INSERT ON {table} BEGIN SELECT RAISE(ABORT,'refused'); END;")).await;
            assert!(db.persist(capture(&tabs), 1).await.is_err(), "{table}");
            for table in [
                "documents",
                "document_text",
                "document_tail",
                "document_pieces",
            ] {
                assert_eq!(count(&db, table).await, 0, "{table}");
            }
            exec(&db, "DROP TRIGGER refuse").await;
            db.persist(capture(&tabs), 2).await.unwrap();
            let mut db = reopen(db, &root).await;
            assert_stored(&mut db, &tabs).await;
        }
    });
}

#[test]
fn the_texts_of_new_documents_go_in_together() {
    block_on(async {
        let (root, mut db) = database().await;
        let mut tabs: Vec<_> = (0..64).map(|n| tab(&format!("text {n}"))).collect();
        for tab in &mut tabs {
            insert(tab, 0, "typed ");
        }
        let save = capture(&tabs);
        statement_counts::take();
        db.persist(save, 1).await.unwrap();
        let run = statement_counts::take();
        for table in ["document_text", "document_tail", "document_pieces"] {
            let inserts = run.starting(&format!("INSERT INTO {table}"));
            assert_eq!(inserts, 64 / 32, "{table}");
        }
        assert_eq!(run.starting("DELETE FROM document_"), 0);
        assert_eq!(run.starting("UPDATE document_"), 0);
        let mut db = reopen(db, &root).await;
        assert_stored(&mut db, &tabs).await;
    });
}

/// Rows alone would let one statement hold 32 full tails, 8 MiB.
#[test]
fn large_tails_go_in_a_few_at_a_time() {
    block_on(async {
        let (_root, mut db) = database().await;
        let mut tabs: Vec<_> = (0..12).map(|_| tab("")).collect();
        for (n, tab) in tabs.iter_mut().enumerate() {
            insert(tab, 0, &n.to_string().repeat(100 * 1024));
            insert(tab, 0, &"t".repeat(100 * 1024));
        }
        let save = capture(&tabs);
        statement_counts::take();
        db.persist(save, 1).await.unwrap();
        // Six tails pass a MiB, and go in as four and two.
        let inserts = statement_counts::take().starting("INSERT INTO document_tail");
        assert_eq!(inserts, 4);
        assert_stored(&mut db, &tabs).await;
    });
}

#[test]
fn a_full_read_lists_the_stored_texts_once_and_still_refuses_a_missing_one() {
    const LIST: &str = "SELECT id FROM document_pieces WHERE part=0";
    block_on(async {
        let (_root, mut db) = database().await;
        let tabs = [tab("kept"), tab("lost")];
        db.persist(capture(&tabs), 1).await.unwrap();
        statement_counts::take();
        db.load(ReadScope::All).await.unwrap();
        assert_eq!(statement_counts::take().starting(LIST), 1);
        let lost = id_of(&tabs[1]);
        exec_for(&db, "DELETE FROM document_pieces WHERE id=?", &lost).await;
        assert!(db.load(ReadScope::All).await.is_err());
        assert_eq!(count(&db, "quarantine").await, 1);
        assert!(db.quarantined.contains_key(&lost) && db.blocked.is_none());
    });
}
