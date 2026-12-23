//! One stored document per path: a save that gives a document a path releases
//! every other document stored under it.
use super::{
    Database, ReadScope, statement_counts,
    test_fixture::{closing, count, database, exec, exec_for, insert, reopen, request, tab},
};
use crate::app::domain::WorkspaceTab;
use crate::app::path_identity::probe_counts;
use futures_lite::future::block_on;
use std::path::{Path, PathBuf};

/// A tab of the file at `path`, which is written when it is not there.
fn file_tab(path: &Path, text: &str) -> WorkspaceTab {
    if !path.exists() {
        std::fs::write(path, text).unwrap();
    }
    at_path(tab(text), path)
}

fn at_path(mut tab: WorkspaceTab, path: &Path) -> WorkspaceTab {
    tab.active_buffer_mut().set_path(Some(path.to_owned()));
    tab
}

fn id_of(tab: &WorkspaceTab) -> String {
    tab.active_buffer().temp_id.clone()
}

/// Gives `tab` the document id `id`, so a test decides the order of writing.
fn with_id(mut tab: WorkspaceTab, id: &str) -> WorkspaceTab {
    tab.active_buffer_mut().temp_id = id.into();
    tab
}

async fn stored_path(db: &Database, id: &str) -> Option<PathBuf> {
    db.read_document(id).await.unwrap().path
}

/// The document a lookup of `path` finds.
async fn found(db: &Database, path: &Path) -> Option<String> {
    db.retained_tab_by_path(&crate::app::CanonicalPathKey::from_path(path))
        .await
        .unwrap()
        .map(|tab| tab.buffers[0].temp_id.clone())
}

/// `id` was released: it is an untitled, edited document that kept its text.
async fn assert_released(db: &mut Database, id: &str, text: &str) {
    let document = db.read_document(id).await.unwrap();
    assert_eq!(document.path, None);
    assert!(document.is_dirty && document.name.ends_with(" (recovered)"));
    assert_eq!(stored_text(db, id).await, text);
}

async fn stored_text(db: &mut Database, id: &str) -> String {
    let tab = db.load_retained_document(id).await.unwrap();
    let document = tab.buffers[0].history_document.as_ref().unwrap();
    document.try_extract_text().unwrap()
}

#[test]
fn renaming_a_file_over_a_closed_one_releases_only_that_one() {
    block_on(async {
        let (root, mut db) = database().await;
        let [a, b, c] = ["a", "b", "c"].map(|name| root.path().join(name));
        let mut live = file_tab(&a, "live");
        let (over, other) = (file_tab(&b, "over"), file_tab(&c, "other"));
        db.persist(request(&[live.clone(), over.clone(), other.clone()]), 1)
            .await
            .unwrap();
        db.persist(request(&[live.clone()]), 2).await.unwrap();
        std::fs::rename(&a, &b).unwrap();
        live = at_path(live, &b);
        db.persist(request(&[live.clone()]), 3).await.unwrap();
        assert_released(&mut db, &id_of(&over), "over").await;
        assert_eq!(stored_path(&db, &id_of(&other)).await, Some(c));
        assert_eq!(found(&db, &b).await, Some(id_of(&live)));
        let mut db = reopen(db, &root).await;
        db.persist(request(&[live.clone()]), 1).await.unwrap();
        assert_released(&mut db, &id_of(&over), "over").await;
        assert_eq!(found(&db, &b).await, Some(id_of(&live)));
        assert_eq!(found(&db, &a).await, None);
    });
}

/// The document written first releases the other one, which then gets its row
/// back under its new name.
#[test]
fn two_files_that_swap_names_in_one_save_keep_both_documents() {
    block_on(async {
        for ids in [["1", "2"], ["2", "1"]] {
            let (root, mut db) = database().await;
            let [a, b] = ["a", "b"].map(|name| root.path().join(name));
            let mut tabs = vec![
                with_id(file_tab(&a, "first"), ids[0]),
                with_id(file_tab(&b, "second"), ids[1]),
            ];
            db.persist(request(&tabs), 1).await.unwrap();
            tabs[0].active_buffer_mut().set_path(Some(b.clone()));
            tabs[1].active_buffer_mut().set_path(Some(a.clone()));
            db.persist(request(&tabs), 2).await.unwrap();
            let mut db = reopen(db, &root).await;
            for (id, path, text) in [(ids[0], &b, "first"), (ids[1], &a, "second")] {
                assert_eq!(stored_path(&db, id).await.as_ref(), Some(path));
                assert_eq!(found(&db, path).await.as_deref(), Some(id));
                assert_eq!(stored_text(&mut db, id).await, text);
                assert_eq!(db.read_document(id).await.unwrap().name, "note");
            }
            assert_eq!(
                db.load(ReadScope::All)
                    .await
                    .unwrap()
                    .unwrap()
                    .manifest
                    .tabs
                    .len(),
                2
            );
        }
    });
}

#[test]
fn a_chain_of_renames_in_one_save_gives_each_document_its_new_name() {
    block_on(async {
        for ids in [["1", "2", "3"], ["3", "2", "1"], ["2", "3", "1"]] {
            let (root, mut db) = database().await;
            let [a, b, c] = ["a", "b", "c"].map(|name| root.path().join(name));
            let mut tabs = vec![
                with_id(file_tab(&a, "first"), ids[0]),
                with_id(file_tab(&b, "second"), ids[1]),
            ];
            db.persist(request(&tabs), 1).await.unwrap();
            std::fs::write(&c, "").unwrap();
            tabs[0].active_buffer_mut().set_path(Some(b.clone()));
            tabs[1].active_buffer_mut().set_path(Some(c.clone()));
            // A document that was never saved takes the name the first gives up.
            tabs.push(with_id(file_tab(&a, "third"), ids[2]));
            db.persist(request(&tabs), 2).await.unwrap();
            for (id, path) in ids.iter().zip([&b, &c, &a]) {
                assert_eq!(stored_path(&db, id).await.as_ref(), Some(path), "{ids:?}");
            }
            assert_eq!(count(&db, "documents WHERE path IS NULL").await, 0);
        }
    });
}

#[test]
fn a_new_document_releases_every_closed_one_of_its_file() {
    block_on(async {
        let (root, mut db) = database().await;
        let path = root.path().join("file");
        let closed = [file_tab(&path, "one"), file_tab(&path, "two")];
        db.persist(request(&closed), 1).await.unwrap();
        db.persist(request(&[]), 2).await.unwrap();
        // Two holders at once, as an older build could leave them.
        for tab in &closed {
            let encoded = path.to_str().unwrap();
            let sql =
                format!("UPDATE documents SET path='{encoded}',path_key='{encoded}' WHERE id=?");
            exec_for(&db, &sql, &id_of(tab)).await;
        }
        let live = file_tab(&path, "three");
        db.persist(request(std::slice::from_ref(&live)), 3)
            .await
            .unwrap();
        let mut db = reopen(db, &root).await;
        assert_eq!(count(&db, "documents WHERE path IS NOT NULL").await, 1);
        assert_eq!(found(&db, &path).await, Some(id_of(&live)));
        for (tab, text) in closed.iter().zip(["one", "two"]) {
            let id = id_of(tab);
            assert_eq!(stored_path(&db, &id).await, None);
            assert_eq!(stored_text(&mut db, &id).await, text);
        }
    });
}

/// A closed tab and an open one can both be new to the store.
#[test]
fn two_new_documents_of_one_file_leave_one_owner_and_both_texts() {
    block_on(async {
        for ids in [["1", "2"], ["2", "1"]] {
            let (root, mut db) = database().await;
            let path = root.path().join("file");
            let closed = with_id(file_tab(&path, "closed"), ids[0]);
            let live = with_id(file_tab(&path, "live"), ids[1]);
            let mut save = closing(&[&closed]);
            save.tabs = request(std::slice::from_ref(&live)).tabs;
            db.persist(save, 1).await.unwrap();
            let mut db = reopen(db, &root).await;
            assert_eq!(count(&db, "documents WHERE path IS NOT NULL").await, 1);
            assert!(found(&db, &path).await.is_some());
            assert_eq!(stored_text(&mut db, ids[0]).await, "closed");
            assert_eq!(stored_text(&mut db, ids[1]).await, "live");
            db.persist(request(&[live]), 1).await.unwrap();
        }
    });
}

#[test]
fn a_missing_file_is_released_by_its_own_spelling_only() {
    block_on(async {
        let (root, mut db) = database().await;
        std::fs::create_dir(root.path().join("folder")).unwrap();
        let path = root.path().join("gone");
        let respelled = root.path().join("folder/../gone");
        let closed = at_path(tab("closed"), &path);
        let other = at_path(tab("other"), &respelled);
        db.persist(request(&[closed.clone(), other.clone()]), 1)
            .await
            .unwrap();
        db.persist(request(&[]), 2).await.unwrap();
        db.persist(request(&[at_path(tab("live"), &path)]), 3)
            .await
            .unwrap();
        assert_released(&mut db, &id_of(&closed), "closed").await;
        assert_eq!(stored_path(&db, &id_of(&other)).await, Some(respelled));
    });
}

#[test]
fn a_protected_document_keeps_its_path() {
    block_on(async {
        let (root, mut db) = database().await;
        let path = root.path().join("file");
        let hurt = file_tab(&path, "hurt");
        db.persist(request(std::slice::from_ref(&hurt)), 1)
            .await
            .unwrap();
        exec(&db, "UPDATE document_pieces SET body=x'00'").await;
        db.load(ReadScope::Shells).await.unwrap();
        assert_eq!(count(&db, "quarantine").await, 1);
        db.persist(request(&[file_tab(&path, "live")]), 2)
            .await
            .unwrap();
        assert_eq!(stored_path(&db, &id_of(&hurt)).await, Some(path));
    });
}

#[cfg(unix)]
#[test]
fn a_hard_link_is_kept_and_a_retargeted_link_is_released() {
    use std::os::unix::fs::symlink;
    block_on(async {
        let (root, mut db) = database().await;
        let [target, other, hard, link] =
            ["target", "other", "hard", "link"].map(|name| root.path().join(name));
        let mut live = file_tab(&target, "live");
        std::fs::write(&other, "").unwrap();
        std::fs::hard_link(&target, &hard).unwrap();
        symlink(&other, &link).unwrap();
        let (hard_tab, link_tab) = (file_tab(&hard, "hard"), file_tab(&link, "link"));
        db.persist(
            request(&[live.clone(), hard_tab.clone(), link_tab.clone()]),
            1,
        )
        .await
        .unwrap();
        db.persist(request(std::slice::from_ref(&live)), 2)
            .await
            .unwrap();
        assert_eq!(
            stored_path(&db, &id_of(&link_tab)).await,
            Some(link.clone())
        );
        std::fs::remove_file(&link).unwrap();
        symlink(&target, &link).unwrap();
        live.active_buffer_mut().is_dirty = true;
        db.persist(request(&[live]), 3).await.unwrap();
        assert_released(&mut db, &id_of(&link_tab), "link").await;
        assert_eq!(stored_path(&db, &id_of(&hard_tab)).await, Some(hard));
    });
}

/// The path of the open document does not change here, only the link of the
/// closed one, first away from the open file and then onto it. A save of the
/// open document has to release the closed one even so: its stored key can be
/// the current one, and of two equal keys the newer row wins a lookup.
#[cfg(unix)]
#[test]
fn a_link_turned_onto_an_open_file_is_released_by_the_next_change_of_that_file() {
    use std::os::unix::fs::symlink;
    block_on(async {
        for led_there_before in [false, true] {
            let (root, mut db) = database().await;
            let [target, other, link] =
                ["target", "other", "link"].map(|name| root.path().join(name));
            std::fs::write(&target, "").unwrap();
            std::fs::write(&other, "").unwrap();
            let turn_to = |file: &Path| {
                let _ = std::fs::remove_file(&link);
                symlink(file, &link).unwrap();
            };
            let mut live = tab("live");
            db.persist(request(std::slice::from_ref(&live)), 1)
                .await
                .unwrap();
            turn_to(if led_there_before { &target } else { &other });
            let closed = file_tab(&link, "closed");
            db.persist(request(&[live.clone(), closed.clone()]), 2)
                .await
                .unwrap();
            turn_to(&other);
            live = at_path(live, &target);
            db.persist(request(std::slice::from_ref(&live)), 3)
                .await
                .unwrap();
            assert_eq!(stored_path(&db, &id_of(&closed)).await, Some(link.clone()));
            turn_to(&target);
            live.active_buffer_mut().show_control_chars = true;
            db.persist(request(std::slice::from_ref(&live)), 4)
                .await
                .unwrap();
            let mut db = reopen(db, &root).await;
            for path in [&target, &link] {
                let owner = found(&db, path).await;
                assert_eq!(owner, Some(id_of(&live)), "before: {led_there_before}");
            }
            assert_released(&mut db, &id_of(&closed), "closed").await;
        }
    });
}

#[test]
fn a_failed_save_releases_nothing_and_the_next_one_does() {
    block_on(async {
        let (root, mut db) = database().await;
        let path = root.path().join("file");
        let closed = file_tab(&path, "closed");
        db.persist(request(std::slice::from_ref(&closed)), 1)
            .await
            .unwrap();
        db.persist(request(&[]), 2).await.unwrap();
        exec(
            &db,
            "CREATE TRIGGER refuse BEFORE INSERT ON tabs BEGIN SELECT RAISE(ABORT,'refused'); END;",
        )
        .await;
        let live = file_tab(&path, "live");
        assert!(
            db.persist(request(std::slice::from_ref(&live)), 3)
                .await
                .is_err()
        );
        assert_eq!(stored_path(&db, &id_of(&closed)).await, Some(path.clone()));
        assert_eq!(found(&db, &path).await, Some(id_of(&closed)));
        exec(&db, "DROP TRIGGER refuse").await;
        db.persist(request(std::slice::from_ref(&live)), 4)
            .await
            .unwrap();
        let mut db = reopen(db, &root).await;
        assert_released(&mut db, &id_of(&closed), "closed").await;
        assert_eq!(found(&db, &path).await, Some(id_of(&live)));
    });
}

/// Counted, because a save that compares each path with every other one is
/// still fast at this size.
#[test]
fn saving_many_files_looks_at_each_stored_path_once() {
    const OPEN: usize = 100;
    const CLOSED: usize = 100;
    const HOLDERS: &str = "SELECT id,path FROM documents";
    block_on(async {
        let (root, mut db) = database().await;
        let mut tabs: Vec<_> = (0..OPEN + CLOSED)
            .map(|n| file_tab(&root.path().join(n.to_string()), "text"))
            .collect();
        let mut measured = async |label: &str, tabs: &[WorkspaceTab], generation| {
            let save = request(tabs);
            statement_counts::take();
            probe_counts::take();
            db.persist(save, generation).await.unwrap();
            let (run, paths) = (statement_counts::take(), probe_counts::take());
            println!("{label}: {} statements, {paths:?}", run.total());
            assert_eq!(paths.compared, 0, "{label}");
            (
                run.starting(HOLDERS),
                run.starting("INSERT INTO documents"),
                paths.filesystem(),
            )
        };
        // An empty store has nothing to release: each path is resolved for its
        // own row, and the rows go in 32 at a time.
        let rows_of_two_hundred = 200 / 32 + 1;
        assert_eq!(
            measured("first save", &tabs, 1).await,
            (0, rows_of_two_hundred, OPEN + CLOSED)
        );
        tabs.truncate(OPEN);
        assert_eq!(measured("half closed", &tabs, 2).await, (0, 0, OPEN));
        for tab in &mut tabs {
            insert(tab, 0, "x");
            tab.active_buffer_mut().is_dirty = true;
        }
        // One read of the stored paths, and one look at each closed one.
        assert_eq!(
            measured("every file edited", &tabs, 3).await,
            (1, 0, OPEN + CLOSED)
        );
        tabs[0].active_buffer_mut().show_control_chars = true;
        assert_eq!(
            measured("one file changed", &tabs, 4).await,
            (1, 0, OPEN + CLOSED)
        );
        assert_eq!(count(&db, "documents WHERE path IS NULL").await, 0);
    });
}
