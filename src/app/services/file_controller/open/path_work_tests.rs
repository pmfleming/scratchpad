//! How much path work opening many files does, on both open paths. The
//! counts are exact where timings are not: comparing each new file with
//! every open one shows as a square here at any size.
use super::{FileController, LoadedPathResult, OpenBatchSummary, ScratchpadApp};
use crate::app::app_state::PendingOpenTabsAction;
use crate::app::app_state::test_support::{loaded_buffer, test_app_with_tabs, write_file};
use crate::app::domain::{OpenFileAliases, WorkspaceTab};
use crate::app::path_identity::probe_counts::{self, PathProbes};
use crate::app::services::background_io::ColdFileShellResult;
use std::path::{Path, PathBuf};

fn files(root: &Path, count: usize) -> Vec<PathBuf> {
    (0..count)
        .map(|index| write_file(root, &format!("file_{index}.txt"), "text\n"))
        .collect()
}

/// Reserves `paths` for opening, as every open does first.
fn reserve(app: &mut ScratchpadApp, paths: &[PathBuf]) {
    let batch = FileController::prepare_open_batch(app, paths.to_vec(), |_, _, _| (), || ());
    assert_eq!(batch.pending_paths, paths);
}

/// Results applied before the event loop gets a turn.
const RESULTS_PER_TURN: usize = 64;

/// The path work of delivering each file as its own streamed result.
fn streamed_open(app: &mut ScratchpadApp, paths: &[PathBuf]) -> PathProbes {
    let results: Vec<_> = paths
        .iter()
        .map(|path| LoadedPathResult {
            missing: false,
            retained_tab: None,
            path: path.clone(),
            disk_state: None,
            result: Ok(loaded_buffer(path)),
        })
        .collect();
    let _ = probe_counts::take();
    reserve(app, paths);
    let mut summary = OpenBatchSummary::default();
    let mut results = results.into_iter().peekable();
    while results.peek().is_some() {
        let mut open_files = OpenFileAliases::default();
        for result in results.by_ref().take(RESULTS_PER_TURN) {
            FileController::process_open_tab_result(app, &mut open_files, &mut summary, result);
        }
    }
    assert_eq!(summary.opened_count, paths.len());
    probe_counts::take()
}

/// The path work of delivering every file in one batch of cold shells.
fn shell_open(app: &mut ScratchpadApp, paths: &[PathBuf]) -> PathProbes {
    let store = app.state.persistence.session_store.clone();
    let shells = paths
        .iter()
        .map(|path| ColdFileShellResult {
            path: path.clone(),
            result: Ok(store.cold_tab_from_imported(&WorkspaceTab::new(loaded_buffer(path)))),
        })
        .collect();
    let _ = probe_counts::take();
    reserve(app, paths);
    let action = PendingOpenTabsAction {
        accumulator: OpenBatchSummary::default(),
        or_new: false,
    };
    FileController::apply_async_cold_file_shells_result(app, action, shells, None);
    probe_counts::take()
}

type Open = fn(&mut ScratchpadApp, &[PathBuf]) -> PathProbes;
const OPENS: [(&str, Open); 2] = [("streamed", streamed_open), ("cold shells", shell_open)];

/// Opens `count` distinct files and checks each became one tab.
fn distinct_open(count: usize, open: Open) -> PathProbes {
    let root = tempfile::tempdir().unwrap();
    let paths = files(root.path(), count);
    let mut app = test_app_with_tabs(root.path(), vec![WorkspaceTab::untitled()]);
    let probes = open(&mut app, &paths);
    assert_eq!(app.tab_manager.tabs.len(), count + 1);
    assert!(app.state.pending_open_file_paths.is_empty());
    probes
}

/// Each file is compared with nothing but the settings file; what is left of
/// the square is one look at every open file per turn of the event loop.
#[test]
fn opening_distinct_files_looks_at_each_a_fixed_number_of_times() {
    const FILES: usize = 200;
    for (name, open) in OPENS {
        let probes = distinct_open(FILES, open);
        assert!(probes.compared <= FILES, "{name}: {probes:?}");
        let looks = 4 * FILES..=16 * FILES;
        assert!(looks.contains(&probes.filesystem()), "{name}: {probes:?}");
    }
}

/// cargo test --release --lib path_work -- --ignored --nocapture
#[test]
#[ignore = "prints the path work of opening up to 1,000 files; run explicitly"]
fn path_work_of_opening_many_files() {
    for (name, open) in OPENS {
        for count in [200, 1_000] {
            let started = std::time::Instant::now();
            let probes = distinct_open(count, open);
            println!(
                "{name}: {count} files, {} compares, {} canonicalized, {} identity checks, {} filesystem probes, {:.0} ms",
                probes.compared,
                probes.canonicalized,
                probes.identities,
                probes.filesystem(),
                started.elapsed().as_secs_f64() * 1e3,
            );
        }
    }
}
