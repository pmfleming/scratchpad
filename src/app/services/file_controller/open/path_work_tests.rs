//! How much path work opening many files does, on both open paths. The
//! counts are exact where timings are not: comparing each new file with
//! every open one shows as a square here at any size.
use super::{FileController, LoadedPathResult, OpenBatchSummary, ScratchpadApp};
use crate::app::app_state::PendingOpenTabsAction;
use crate::app::app_state::test_support::{loaded_buffer, test_app_with_tabs, write_file};
use crate::app::domain::WorkspaceTab;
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
    for path in paths {
        assert!(app.tab_manager.find_tab_by_path(path).is_none());
        assert!(FileController::reserve_pending_open_path(app, path));
    }
}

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
    for result in results {
        FileController::process_open_tab_result(app, &mut summary, result);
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

#[test]
fn both_open_paths_report_their_path_work() {
    for (name, open) in OPENS {
        let probes = distinct_open(4, open);
        assert!(probes.compared > 0, "{name}: {probes:?}");
        assert!(probes.filesystem() > probes.compared, "{name}: {probes:?}");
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
