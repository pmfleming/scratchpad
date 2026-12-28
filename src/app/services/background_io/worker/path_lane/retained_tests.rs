//! Opening paths whose documents the session store may still hold.
use super::{
    BackgroundIoResult, LoadedPathResult, PathLoadRequest, load_paths, stream_cold_file_shells,
};
use crate::app::CanonicalPathKey;
use crate::app::domain::{BufferState, WorkspaceTab};
use crate::app::services::session_store::{ReopenBatch, SessionStore};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A tab of the file at `path`, whose text is its name.
fn file_tab(path: &Path) -> WorkspaceTab {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    std::fs::write(path, &name).unwrap();
    WorkspaceTab::new(BufferState::new(name.clone(), name, Some(path.to_owned())))
}

/// `count` files that were open in a session of their own and closed again.
fn retained(root: &Path, count: usize) -> (SessionStore, Vec<PathBuf>) {
    let paths = files(root, "stored", count);
    let tabs: Vec<_> = paths.iter().map(|path| file_tab(path)).collect();
    let store = SessionStore::new(root.join("session"));
    store.persist(&tabs, 0, 16.0, false).unwrap();
    store.persist(&[], 0, 16.0, false).unwrap();
    (store, paths)
}

fn files(root: &Path, name: &str, count: usize) -> Vec<PathBuf> {
    let paths: Vec<_> = (0..count)
        .map(|n| root.join(format!("{name}-{n:05}")))
        .collect();
    for path in &paths {
        std::fs::write(path, path.file_name().unwrap().as_encoded_bytes()).unwrap();
    }
    paths
}

fn hard_links(root: &Path, of: &[PathBuf]) -> Vec<PathBuf> {
    let link = |(n, file): (usize, &PathBuf)| {
        let link = root.join(format!("link-{n:05}"));
        std::fs::hard_link(file, &link).unwrap();
        link
    };
    of.iter().enumerate().map(link).collect()
}

/// Loads `paths` as one batch while the files of `claimed` are open.
fn load(store: &SessionStore, paths: &[PathBuf], claimed: &[PathBuf]) -> Vec<LoadedPathResult> {
    let claimed = claimed.iter().map(|path| CanonicalPathKey::from_path(path));
    let batch = ReopenBatch::new(store.clone(), claimed.collect(), paths.len());
    let batch = Arc::new(batch);
    let requests = paths.iter().map(|path| PathLoadRequest::Retained {
        path: path.clone(),
        batch: batch.clone(),
    });
    load_paths(requests.collect())
}

/// The shells of all `paths` but the last, which is loaded with its text.
fn shells(store: &SessionStore, paths: &[PathBuf]) -> Vec<super::ColdFileShellResult> {
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = super::Sender::new(tx, crate::app::services::repaint::RepaintSignal::default());
    assert!(!stream_cold_file_shells(
        1,
        paths.to_vec(),
        store,
        false,
        &tx
    ));
    drop(tx);
    let last = rx.into_iter().last().unwrap();
    let BackgroundIoResult::ColdFileShellsBuilt { shells, .. } = last else {
        panic!("the shells must end the request");
    };
    shells
}

#[test]
#[ignore = "manual measurement of reopening files beside many stored and open ones"]
fn measure_opening_two_hundred_files() {
    const OPENED: usize = 200;
    for stored in [0, 1_000, 10_000] {
        let root = tempfile::tempdir().unwrap();
        let (store, paths) = retained(root.path(), stored);
        let new = files(root.path(), "new", OPENED);
        let links = hard_links(root.path(), &paths[..OPENED.min(stored)]);
        let hits = &paths[..OPENED.min(stored)];
        let open = files(root.path(), "open", stored);
        for (set, opened) in [("new", &new[..]), ("stored", hits), ("aliases", &links[..])] {
            if opened.is_empty() {
                continue;
            }
            let time = |label: &str, run: &dyn Fn() -> usize| {
                let start = std::time::Instant::now();
                let found = run();
                let known = if set == "new" { 0 } else { OPENED };
                assert!([known, known.saturating_sub(1), known.min(1)].contains(&found));
                println!(
                    "stored={stored} opened={set} {label} found={found} ms={:.2}",
                    start.elapsed().as_secs_f64() * 1e3
                );
            };
            let kept = |loaded: Vec<LoadedPathResult>| {
                loaded.iter().filter(|l| l.retained_tab.is_some()).count()
            };
            time("one path", &|| kept(load(&store, &opened[..1], &[])));
            time("streamed", &|| kept(load(&store, opened, &[])));
            time("streamed beside open files", &|| {
                kept(load(&store, opened, &open))
            });
            time("cold shells", &|| {
                let shells = shells(&store, opened);
                let kept = |s: &&super::ColdFileShellResult| {
                    s.result.as_ref().is_ok_and(|(_, cold)| cold.reopened)
                };
                shells.iter().filter(kept).count()
            });
        }
    }
}
