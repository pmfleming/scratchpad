//! Batches of opened paths against the documents the store still holds.
use super::{CanonicalPathKey, ImportContext, ReopenBatch, SessionStore};
use crate::app::domain::{BufferState, WorkspaceTab};
use crate::app::path_identity::probe_counts;
use std::path::{Path, PathBuf};

const LIST: &str = "SELECT id,path,path_key FROM documents WHERE path IS NOT NULL";

fn file_tab(path: &Path, text: &str) -> WorkspaceTab {
    std::fs::write(path, text).unwrap();
    WorkspaceTab::new(BufferState::new(
        "note".into(),
        text.into(),
        Some(path.to_owned()),
    ))
}

fn save(store: &SessionStore, tabs: &[WorkspaceTab]) {
    store.persist(tabs, 0, 16.0, false).unwrap();
}

/// A store with a closed document for each file of `names`, saved in this
/// order; the files and the document ids.
fn closed<const N: usize>(
    names: [&str; N],
) -> (tempfile::TempDir, SessionStore, [PathBuf; N], [String; N]) {
    let root = tempfile::tempdir().unwrap();
    let store = SessionStore::new(root.path().join("session"));
    let paths = names.map(|name| root.path().join(name));
    let tabs = paths
        .each_ref()
        .map(|path| file_tab(path, &path.file_name().unwrap().to_string_lossy()));
    for tab in &tabs {
        save(&store, std::slice::from_ref(tab));
    }
    save(&store, &[]);
    let ids = tabs.map(|tab| tab.active_buffer().temp_id.clone());
    (root, store, paths, ids)
}

fn batch(store: &SessionStore, claimed: &[PathBuf], paths: usize) -> ReopenBatch {
    let claimed = claimed.iter().map(|path| CanonicalPathKey::from_path(path));
    ReopenBatch::new(store.clone(), claimed.collect(), paths)
}

/// The document found for `path`, by loading it and as a shell.
fn found(batch: &ReopenBatch, path: &Path) -> Option<String> {
    let id = |tab: WorkspaceTab| tab.active_buffer().temp_id.clone();
    let loaded = batch.reopen(path, &ImportContext::default()).unwrap();
    let mut shells = batch.cold_tabs(&[path.to_owned()]).unwrap();
    let (loaded, shell) = (
        loaded.map(id),
        shells.remove(0).unwrap().map(|tab| id(tab.0)),
    );
    assert_eq!(loaded, shell, "{}", path.display());
    loaded
}

/// The documents found for `paths`, the same for a lone path and in a batch.
#[track_caller]
fn assert_found(store: &SessionStore, paths: &[(&Path, Option<&String>)]) {
    let shared = batch(store, &[], 2);
    for (path, id) in paths {
        for batch in [&shared, &batch(store, &[], 1)] {
            assert_eq!(found(batch, path).as_ref(), *id, "{}", path.display());
        }
    }
}

#[cfg(unix)]
#[test]
fn a_file_is_found_by_every_name_that_leads_to_it_now() {
    use std::os::unix::fs::symlink;
    let (root, store, [a, b, link], [a_id, b_id, link_id]) = closed(["a", "b", "link"]);
    let [hard, soft, new, missing] =
        ["hard", "soft", "new", "missing"].map(|name| root.path().join(name));
    std::fs::hard_link(&a, &hard).unwrap();
    symlink(&b, &soft).unwrap();
    std::fs::write(&new, "").unwrap();
    // The document of `link` was saved while `link` was a file of its own.
    let turned = root.path().join("turned");
    std::fs::rename(&link, &turned).unwrap();
    symlink(&new, &link).unwrap();
    assert_found(
        &store,
        &[
            (&a, Some(&a_id)),
            (&hard, Some(&a_id)),
            (&soft, Some(&b_id)),
            (&link, Some(&link_id)),
            (&new, Some(&link_id)),
            (&turned, None),
            (&missing, None),
        ],
    );
}

#[test]
fn a_file_that_is_gone_is_found_by_its_own_spelling() {
    let (root, store, [a], [id]) = closed(["a"]);
    std::fs::remove_file(&a).unwrap();
    std::fs::create_dir(root.path().join("folder")).unwrap();
    let respelled = root.path().join("folder/../a");
    assert_found(&store, &[(&a, Some(&id)), (&respelled, None)]);
}

/// Two documents of one file: the one whose key is current wins, and without
/// such a key the newest.
#[test]
fn a_current_key_wins_and_then_the_newest_document() {
    let (_root, store, [a, b], [a_id, b_id]) = closed(["a", "b"]);
    std::fs::remove_file(&b).unwrap();
    std::fs::hard_link(&a, &b).unwrap();
    assert_found(&store, &[(&a, Some(&a_id)), (&b, Some(&b_id))]);
    store.exec_for_test("UPDATE documents SET path_key='/old'");
    assert_found(&store, &[(&a, Some(&b_id)), (&b, Some(&b_id))]);
}

#[test]
fn a_document_that_lost_its_path_during_the_batch_is_not_taken() {
    let (_root, store, [a, b, c], [a_id, _, c_id]) = closed(["a", "b", "c"]);
    let batch = batch(&store, &[], 3);
    assert_eq!(found(&batch, &a), Some(a_id));
    // The list is read. Another document takes the file of `b`, that of `c`
    // is forgotten.
    let other = file_tab(&b, "other");
    save(&store, std::slice::from_ref(&other));
    store.exec_for_test(&format!("DELETE FROM documents WHERE id='{c_id}'"));
    assert_eq!(
        found(&batch, &b).as_ref(),
        Some(&other.active_buffer().temp_id)
    );
    assert_eq!(found(&batch, &c), None);
}

#[test]
fn a_batch_keeps_the_text_of_documents_whose_files_are_open() {
    let (root, store, [a, b, c], _) = closed(["a", "b", "c"]);
    let alias = root.path().join("alias");
    std::fs::hard_link(&b, &alias).unwrap();
    let batch = batch(&store, &[a.clone(), alias], 3);
    for (path, text, kept) in [(&c, "c", true), (&b, "b", false), (&a, "a", false)] {
        let tab = batch.reopen(path, &ImportContext::default()).unwrap();
        let tab = tab.unwrap();
        assert_eq!(tab.active_buffer().text(), text);
        assert_eq!(tab.active_buffer().path.is_some(), kept, "{text}");
    }
}

/// Counted: each opened, stored and open file is looked at once, whatever the
/// size of the batch, and the store is asked once for its paths.
#[test]
fn a_batch_looks_at_each_file_once() {
    const FILES: usize = 100;
    let root = tempfile::tempdir().unwrap();
    let names = |name: &str| -> Vec<PathBuf> {
        let path = |n| root.path().join(format!("{name}-{n}"));
        (0..FILES).map(path).collect()
    };
    let (stored, links, new, open) = (names("stored"), names("link"), names("new"), names("open"));
    let tabs: Vec<_> = stored.iter().map(|path| file_tab(path, "text")).collect();
    let store = SessionStore::new(root.path().join("session"));
    save(&store, &tabs);
    save(&store, &[]);
    for (from, to) in stored.iter().zip(&links) {
        std::fs::hard_link(from, to).unwrap();
    }
    for path in new.iter().chain(&open) {
        std::fs::write(path, "").unwrap();
    }
    let measured = |label: &str, paths: &[PathBuf], shells: bool, claimed: &[PathBuf]| {
        let batch = batch(&store, claimed, paths.len());
        probe_counts::take();
        store.statement_runs_for_test("");
        let tabs = if shells {
            let found = batch.cold_tabs(paths).unwrap();
            found.into_iter().filter_map(Result::unwrap).count()
        } else {
            let reopen = |path: &PathBuf| batch.reopen(path, &ImportContext::default()).unwrap();
            paths.iter().filter_map(reopen).count()
        };
        let probes = probe_counts::take();
        println!("{label}: {tabs} tabs, {probes:?}");
        assert_eq!(store.statement_runs_for_test(LIST), 1, "{label}");
        (tabs, probes)
    };
    for shells in [false, true] {
        let (tabs, probes) = measured("new files", &new, shells, &[]);
        assert_eq!((tabs, probes.compared, probes.observed), (0, 0, 2 * FILES));
        let (tabs, probes) = measured("other names", &links, shells, &[]);
        assert_eq!(tabs, FILES);
        assert_eq!(probes.compared, FILES);
    }
    let (tabs, probes) = measured("beside open files", &stored, false, &open);
    // Each path once for its document, once for the open files.
    assert_eq!((tabs, probes.observed), (FILES, 3 * FILES));
    assert_eq!((probes.compared, probes.identities), (FILES, 0));
}
