mod bulk_close;
mod capture_typing;
mod editor_frames;
mod history_replay;
mod markdown_fences;
pub use bulk_close::{run_bulk_close_profile, run_restored_handles_profile};
pub use capture_typing::{CaptureTypingFixture, CapturedDocument};
pub use editor_frames::{
    CommandFrame, EDITOR_FRAME_BUDGET_MS, EDITOR_FRAME_P99_BUDGET_MS, EDITOR_FRAME_WARMUP_FRAMES,
    EditorFrameFixture, EditorFrameHarness, EditorFrameInteraction, EditorFrameWorkload,
    FrameLatencySummary, TableShape, assert_no_markdown_work, table_document,
};
pub use history_replay::{HistoryReplayFixture, type_in_buffer};
pub use markdown_fences::{
    DenseFenceProfile, EditCostMeasurement, FenceBuildMeasurement, MarkdownFenceProfile,
    run_dense_fence_profile, run_markdown_fence_index_profile,
};
pub mod fixtures;
pub mod outcomes;
pub mod process_metrics;
mod render;
pub mod residency;
mod resource_fixtures;
pub use resource_fixtures::SearchResultFixture;
mod search_shapes;
pub use search_shapes::{SearchShape, search_shape_sample};
mod session_restore;
pub use session_restore::{RestoredTabs, restorable_tabs, run_session_restore_profile};
pub mod support;
#[cfg(test)]
mod tests;
mod workflows;
pub use workflows::{
    run_file_first_render_preparation, run_live_text_bulk_profile,
    run_live_text_crlf_paste_profile, run_live_text_io_profile, run_live_text_paste_profile,
    search_workflow_sample,
};

use crate::ScratchpadApp;
use crate::app::app_state::{SearchScope, prepare_context_before_first_frame, search_runtime};
use crate::app::commands::{AppCommand, SearchCommand, WorkspaceCommand};
use eframe::egui;
pub use render::{
    RenderPreparationSample, UiRenderFrameHarness, run_document_snapshot_profile,
    run_paste_stress_profile, run_scroll_stress_profile, run_ui_render_frame_profile,
    run_viewport_extraction_profile, ui_render_frame_metrics, ui_scroll_frame_metrics,
};
use std::hint::black_box;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use support::{
    alternating_axis, bouncing_indices, build_balanced_tile_tab, build_search_current_scope_tab,
    build_view_dense_tab, collect_split_paths, cycle_profile_views, install_navigation_workspace,
    install_profile_tab, install_search_all_tabs, rebalance_profile_tab,
    rebalance_profile_tab_views, resize_profile_splits, sum_profile_iterations,
    target_match_count_for_tab, wait_for_app_state_search_matches, with_isolated_app,
    with_steady_state_app,
};

/// Complete production matching; UI publication has its own workflow probes.
pub fn search_snapshot_ranges(
    snapshot: &crate::app::domain::DocumentSnapshot,
    program: &crate::app::services::search::SearchProgram,
) -> Option<Vec<std::ops::Range<usize>>> {
    crate::app::app_state::profile_snapshot_search(snapshot, program)
}

pub const KB: usize = 1024;
pub const MB: usize = 1024 * KB;
pub const GB: usize = 1024 * MB;

pub fn human_bytes(value: usize) -> String {
    if value >= GB {
        format!("{:.1} GB", value as f64 / GB as f64)
    } else if value >= MB {
        format!("{:.1} MB", value as f64 / MB as f64)
    } else if value >= KB {
        format!("{:.0} KB", value as f64 / KB as f64)
    } else {
        format!("{value} B")
    }
}

pub fn panic_payload_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else if let Some(message) = payload.downcast_ref::<&'static str>() {
        (*message).to_owned()
    } else {
        "unknown panic".to_owned()
    }
}
pub(crate) const RECOMMENDED_TAB_OPERATION_TABS: usize = 64;
pub(crate) const RECOMMENDED_TAB_OPERATION_VIEWS_PER_TAB: usize = 10;
pub(crate) const RECOMMENDED_TAB_OPERATION_BYTES_PER_BUFFER: usize = 48 * KB;
pub(crate) const RECOMMENDED_TAB_OPERATION_ITERATIONS: usize = 64;
pub(crate) const RECOMMENDED_TAB_TILE_COUNT: usize = 16;
pub(crate) const RECOMMENDED_TAB_TILE_BYTES: usize = 64 * KB;
pub(crate) const RECOMMENDED_TAB_TILE_ITERATIONS: usize = 48;
pub(crate) const RECOMMENDED_TAB_STRIP_FRAME_TABS: usize = 10_000;
pub(crate) const RECOMMENDED_TAB_STRIP_FRAME_ITERATIONS: usize = 20;
pub(crate) const RECOMMENDED_VIEW_NAVIGATION_VIEWS: usize = 24;
pub(crate) const RECOMMENDED_VIEW_NAVIGATION_BYTES_PER_BUFFER: usize = 48 * KB;
pub(crate) const RECOMMENDED_VIEW_NAVIGATION_ITERATIONS: usize = 120;
pub(crate) const RECOMMENDED_SEARCH_CURRENT_FILES: usize = 16;
pub(crate) const RECOMMENDED_SEARCH_CURRENT_BYTES_PER_FILE: usize = 24 * KB;
pub(crate) const RECOMMENDED_SEARCH_CURRENT_ITERATIONS: usize = 10;
pub(crate) const RECOMMENDED_SEARCH_ALL_TABS: usize = 16;
pub(crate) const RECOMMENDED_SEARCH_ALL_BYTES_PER_TAB: usize = 16 * KB;
pub(crate) const RECOMMENDED_SEARCH_ALL_ITERATIONS: usize = 10;
pub(crate) const RECOMMENDED_SEARCH_DISPATCH_CURRENT_FILES: usize = 64;
pub(crate) const RECOMMENDED_SEARCH_DISPATCH_ALL_TABS: usize = 64;
pub(crate) const RECOMMENDED_SEARCH_DISPATCH_BYTES_PER_ITEM: usize = 24 * KB;
pub(crate) const RECOMMENDED_SEARCH_DISPATCH_ITERATIONS: usize = 32;
pub(crate) const RECOMMENDED_DOCUMENT_SNAPSHOT_BYTES: usize = 4 * MB;
pub(crate) const RECOMMENDED_DOCUMENT_SNAPSHOT_ITERATIONS: usize = 128;
pub(crate) const RECOMMENDED_VIEWPORT_EXTRACTION_BYTES: usize = 4 * MB;
pub(crate) const RECOMMENDED_VIEWPORT_EXTRACTION_ITERATIONS: usize = 96;
pub(crate) const RECOMMENDED_SCROLL_STRESS_BYTES: usize = MB;
pub(crate) const RECOMMENDED_SCROLL_STRESS_ITERATIONS: usize = 28;
pub const RECOMMENDED_UI_RENDER_FRAME_BYTES: usize = 256 * KB;
pub(crate) const RECOMMENDED_UI_RENDER_FRAME_ITERATIONS: usize = 120;
pub(crate) const RECOMMENDED_PASTE_STRESS_BASE_BYTES: usize = MB;
pub(crate) const RECOMMENDED_PASTE_STRESS_INSERT_BYTES: usize = 128 * KB;
pub(crate) const RECOMMENDED_PASTE_STRESS_ITERATIONS: usize = 20;
pub(crate) const RECOMMENDED_SPLIT_STRESS_TILES: usize = 12;
pub(crate) const RECOMMENDED_SPLIT_STRESS_BYTES_PER_TILE: usize = 256 * KB;
pub(crate) const RECOMMENDED_SPLIT_STRESS_ITERATIONS: usize = 24;

/// How long opening a many-file batch may take before a probe reports it as
/// unfinished rather than timing part of it.
const MANY_FILE_OPEN_TIMEOUT: Duration = Duration::from_secs(30);

/// Tabs that hold an opened file, hydrated or cold.
fn installed_file_count(app: &ScratchpadApp) -> usize {
    app.tab_manager
        .tabs
        .iter()
        .filter(|tab| tab.buffers.buffer.path.is_some())
        .count()
}

#[derive(Clone, Copy, Debug)]
pub struct ManyFileFirstVisibleProfile {
    pub first_visible_ns: u128,
    pub background_completion_ns: u128,
    pub active_buffer_bytes: usize,
    pub tab_count_after_completion: usize,
    pub installed_file_count: usize,
}

/// Exercise the production staged-open path: hydrate the selected file before
/// returning, build all inactive cold shells on the path lane, then install the
/// completed shell batch without blocking first-visible latency.
pub fn run_many_file_first_visible_profile(paths: Vec<PathBuf>) -> ManyFileFirstVisibleProfile {
    let session_root = support::unique_profile_session_root("many-file-first-visible");
    let store = crate::app::services::session_store::SessionStore::new(session_root.clone());
    let mut app = ScratchpadApp::with_session_store(store);
    app.set_session_persist_on_drop(false);

    let requested_file_count = paths.len();
    assert!(!paths.is_empty(), "nonempty first-visible workload");
    let expected_path = paths[requested_file_count - 1].clone();
    let ctx = egui::Context::default();
    prepare_context_before_first_frame(&mut app, &ctx);
    // `None`, which no loaded buffer matches, when the fixture is not there.
    let expected_bytes = std::fs::metadata(&expected_path)
        .ok()
        .map(|file| file.len() as usize);
    let start = Instant::now();
    crate::app::services::file_controller::FileController::open_paths_async(&mut app, paths);
    workflows::render_opened_file(&mut app, &ctx, &expected_path);
    let first_visible_ns = start.elapsed().as_nanos();
    let active_buffer_bytes = app
        .tab_manager
        .active_tab()
        .map(|tab| tab.active_buffer().document().piece_tree().len_bytes())
        .unwrap_or_default();
    assert_eq!(
        Some(active_buffer_bytes),
        expected_bytes,
        "selected fixture must be loaded before first-visible timing is accepted"
    );
    assert!(
        app.wait_for_background_io_idle_timeout(MANY_FILE_OPEN_TIMEOUT),
        "many-file background installation did not complete"
    );
    let background_completion_ns = start.elapsed().as_nanos();
    let tab_count_after_completion = app.tab_manager.tabs.len();
    let installed_file_count = installed_file_count(&app);
    assert_eq!(
        installed_file_count, requested_file_count,
        "all requested files must be installed before reporting completion"
    );
    drop(app);
    let _ = std::fs::remove_dir_all(session_root);

    ManyFileFirstVisibleProfile {
        first_visible_ns,
        background_completion_ns,
        active_buffer_bytes,
        tab_count_after_completion,
        installed_file_count,
    }
}

pub(super) const PROFILE_QUERY: &str = "needle";
const PROFILE_RESET_QUERY: &str = "zzzz-no-match";
pub(super) const SEARCH_VIEW_DUPLICATES_PER_TAB: usize = 4;

/// What a `profile_*` binary runs and prints: the workload's name, the parameters
/// it runs with, and the name of the total its runner returns.
struct ProfileBin {
    workload: &'static str,
    params: &'static [(&'static str, usize)],
    total: &'static str,
    run: fn() -> u128,
}

/// Run one profile binary's workload and print its single summary line.
fn run_profile_bin(bin: &ProfileBin) {
    let total = black_box((bin.run)());
    let params: String = bin
        .params
        .iter()
        .map(|(name, value)| format!(" {name}={value}"))
        .collect();
    println!("{}{params} {}={total}", bin.workload, bin.total);
}

const DOCUMENT_SNAPSHOT_BIN: ProfileBin = ProfileBin {
    workload: "document_snapshot_profile",
    params: &[
        ("bytes", RECOMMENDED_DOCUMENT_SNAPSHOT_BYTES),
        ("iterations", RECOMMENDED_DOCUMENT_SNAPSHOT_ITERATIONS),
    ],
    total: "total",
    run: || {
        run_document_snapshot_profile(
            RECOMMENDED_DOCUMENT_SNAPSHOT_BYTES,
            RECOMMENDED_DOCUMENT_SNAPSHOT_ITERATIONS,
        ) as u128
    },
};

pub fn run_profile_document_snapshot_bin() {
    run_profile_bin(&DOCUMENT_SNAPSHOT_BIN);
}

const PASTE_STRESS_BIN: ProfileBin = ProfileBin {
    workload: "paste_stress_profile",
    params: &[
        ("base_bytes", RECOMMENDED_PASTE_STRESS_BASE_BYTES),
        ("insert_bytes", RECOMMENDED_PASTE_STRESS_INSERT_BYTES),
        ("iterations", RECOMMENDED_PASTE_STRESS_ITERATIONS),
    ],
    total: "total_work",
    run: || {
        run_paste_stress_profile(
            RECOMMENDED_PASTE_STRESS_BASE_BYTES,
            RECOMMENDED_PASTE_STRESS_INSERT_BYTES,
            RECOMMENDED_PASTE_STRESS_ITERATIONS,
        ) as u128
    },
};

pub fn run_profile_paste_stress_bin() {
    run_profile_bin(&PASTE_STRESS_BIN);
}

const SCROLL_STRESS_BIN: ProfileBin = ProfileBin {
    workload: "scroll_stress_profile",
    params: &[
        ("bytes", RECOMMENDED_SCROLL_STRESS_BYTES),
        ("iterations", RECOMMENDED_SCROLL_STRESS_ITERATIONS),
    ],
    total: "total_rows",
    run: || {
        run_scroll_stress_profile(
            RECOMMENDED_SCROLL_STRESS_BYTES,
            RECOMMENDED_SCROLL_STRESS_ITERATIONS,
        ) as u128
    },
};

pub fn run_profile_scroll_stress_bin() {
    run_profile_bin(&SCROLL_STRESS_BIN);
}

const SEARCH_ALL_TABS_BIN: ProfileBin = ProfileBin {
    workload: "search_all_tabs_profile",
    params: &[
        ("tabs", RECOMMENDED_SEARCH_ALL_TABS),
        ("bytes_per_tab", RECOMMENDED_SEARCH_ALL_BYTES_PER_TAB),
        ("iterations", RECOMMENDED_SEARCH_ALL_ITERATIONS),
    ],
    total: "total_matches",
    run: || {
        run_search_all_tabs_profile(
            RECOMMENDED_SEARCH_ALL_TABS,
            RECOMMENDED_SEARCH_ALL_BYTES_PER_TAB,
            RECOMMENDED_SEARCH_ALL_ITERATIONS,
        ) as u128
    },
};

pub fn run_profile_search_all_tabs_bin() {
    run_profile_bin(&SEARCH_ALL_TABS_BIN);
}

const SEARCH_CURRENT_APP_STATE_BIN: ProfileBin = ProfileBin {
    workload: "search_current_app_state_profile",
    params: &[
        ("files", RECOMMENDED_SEARCH_CURRENT_FILES),
        ("bytes_per_file", RECOMMENDED_SEARCH_CURRENT_BYTES_PER_FILE),
        ("iterations", RECOMMENDED_SEARCH_CURRENT_ITERATIONS),
    ],
    total: "total_matches",
    run: || {
        run_search_current_app_state_profile(
            RECOMMENDED_SEARCH_CURRENT_FILES,
            RECOMMENDED_SEARCH_CURRENT_BYTES_PER_FILE,
            RECOMMENDED_SEARCH_CURRENT_ITERATIONS,
        ) as u128
    },
};

pub fn run_profile_search_current_app_state_bin() {
    run_profile_bin(&SEARCH_CURRENT_APP_STATE_BIN);
}

const SPLIT_STRESS_BIN: ProfileBin = ProfileBin {
    workload: "split_stress_profile",
    params: &[
        ("tiles", RECOMMENDED_SPLIT_STRESS_TILES),
        ("bytes_per_tile", RECOMMENDED_SPLIT_STRESS_BYTES_PER_TILE),
        ("iterations", RECOMMENDED_SPLIT_STRESS_ITERATIONS),
    ],
    total: "total_actions",
    run: || {
        run_split_stress_profile(
            RECOMMENDED_SPLIT_STRESS_TILES,
            RECOMMENDED_SPLIT_STRESS_BYTES_PER_TILE,
            RECOMMENDED_SPLIT_STRESS_ITERATIONS,
        ) as u128
    },
};

pub fn run_profile_split_stress_bin() {
    run_profile_bin(&SPLIT_STRESS_BIN);
}

const TAB_OPERATIONS_BIN: ProfileBin = ProfileBin {
    workload: "tab_operations_profile",
    params: &[
        ("tabs", RECOMMENDED_TAB_OPERATION_TABS),
        ("views_per_tab", RECOMMENDED_TAB_OPERATION_VIEWS_PER_TAB),
        (
            "bytes_per_buffer",
            RECOMMENDED_TAB_OPERATION_BYTES_PER_BUFFER,
        ),
        ("iterations", RECOMMENDED_TAB_OPERATION_ITERATIONS),
    ],
    total: "total_actions",
    run: || {
        run_tab_operations_profile(
            RECOMMENDED_TAB_OPERATION_TABS,
            RECOMMENDED_TAB_OPERATION_ITERATIONS,
        ) as u128
    },
};

pub fn run_profile_tab_operations_bin() {
    run_profile_bin(&TAB_OPERATIONS_BIN);
}

const TAB_TILE_LAYOUT_BIN: ProfileBin = ProfileBin {
    workload: "tab_tile_layout_profile",
    params: &[
        ("tiles", RECOMMENDED_TAB_TILE_COUNT),
        ("bytes_per_tile", RECOMMENDED_TAB_TILE_BYTES),
        ("iterations", RECOMMENDED_TAB_TILE_ITERATIONS),
    ],
    total: "total_actions",
    run: || {
        run_tab_tile_layout_profile(
            RECOMMENDED_TAB_TILE_COUNT,
            RECOMMENDED_TAB_TILE_BYTES,
            RECOMMENDED_TAB_TILE_ITERATIONS,
        ) as u128
    },
};

pub fn run_profile_tab_tile_layout_bin() {
    run_profile_bin(&TAB_TILE_LAYOUT_BIN);
}

const TAB_STRIP_FRAME_BIN: ProfileBin = ProfileBin {
    workload: "tab_strip_frame_profile",
    params: &[
        ("tabs", RECOMMENDED_TAB_STRIP_FRAME_TABS),
        ("iterations", RECOMMENDED_TAB_STRIP_FRAME_ITERATIONS),
    ],
    total: "total_ns",
    run: || {
        run_tab_strip_frame_profile(
            RECOMMENDED_TAB_STRIP_FRAME_TABS,
            RECOMMENDED_TAB_STRIP_FRAME_ITERATIONS,
        )
    },
};

pub fn run_profile_tab_strip_frame_bin() {
    run_profile_bin(&TAB_STRIP_FRAME_BIN);
}

const VIEW_NAVIGATION_BIN: ProfileBin = ProfileBin {
    workload: "view_navigation_profile",
    params: &[
        ("views", RECOMMENDED_VIEW_NAVIGATION_VIEWS),
        (
            "bytes_per_buffer",
            RECOMMENDED_VIEW_NAVIGATION_BYTES_PER_BUFFER,
        ),
        ("iterations", RECOMMENDED_VIEW_NAVIGATION_ITERATIONS),
    ],
    total: "total_activations",
    run: || {
        run_view_navigation_profile(
            RECOMMENDED_VIEW_NAVIGATION_VIEWS,
            RECOMMENDED_VIEW_NAVIGATION_BYTES_PER_BUFFER,
            RECOMMENDED_VIEW_NAVIGATION_ITERATIONS,
        ) as u128
    },
};

pub fn run_profile_view_navigation_bin() {
    run_profile_bin(&VIEW_NAVIGATION_BIN);
}

const VIEWPORT_EXTRACTION_BIN: ProfileBin = ProfileBin {
    workload: "viewport_extraction_profile",
    params: &[
        ("bytes", RECOMMENDED_VIEWPORT_EXTRACTION_BYTES),
        ("iterations", RECOMMENDED_VIEWPORT_EXTRACTION_ITERATIONS),
    ],
    total: "total",
    run: || {
        run_viewport_extraction_profile(
            RECOMMENDED_VIEWPORT_EXTRACTION_BYTES,
            RECOMMENDED_VIEWPORT_EXTRACTION_ITERATIONS,
        ) as u128
    },
};

pub fn run_profile_viewport_extraction_bin() {
    run_profile_bin(&VIEWPORT_EXTRACTION_BIN);
}

const UI_RENDER_FRAME_BIN: ProfileBin = ProfileBin {
    workload: "ui_render_frame_profile",
    params: &[
        ("bytes", RECOMMENDED_UI_RENDER_FRAME_BYTES),
        ("iterations", RECOMMENDED_UI_RENDER_FRAME_ITERATIONS),
    ],
    total: "total_ns",
    run: || {
        run_ui_render_frame_profile(
            RECOMMENDED_UI_RENDER_FRAME_BYTES,
            RECOMMENDED_UI_RENDER_FRAME_ITERATIONS,
        )
    },
};

pub fn run_profile_ui_render_frame_bin() {
    run_profile_bin(&UI_RENDER_FRAME_BIN);
}

pub fn run_profile_search_dispatch_bin() {
    let current_total = black_box(run_search_dispatch_current_profile(
        RECOMMENDED_SEARCH_DISPATCH_CURRENT_FILES,
        RECOMMENDED_SEARCH_DISPATCH_BYTES_PER_ITEM,
        RECOMMENDED_SEARCH_DISPATCH_ITERATIONS,
    ));
    let all_total = black_box(run_search_dispatch_all_tabs_profile(
        RECOMMENDED_SEARCH_DISPATCH_ALL_TABS,
        RECOMMENDED_SEARCH_DISPATCH_BYTES_PER_ITEM,
        RECOMMENDED_SEARCH_DISPATCH_ITERATIONS,
    ));
    println!(
        "search_dispatch_profile current_files={} all_tabs={} bytes_per_item={} iterations={} current_total={} all_total={}",
        RECOMMENDED_SEARCH_DISPATCH_CURRENT_FILES,
        RECOMMENDED_SEARCH_DISPATCH_ALL_TABS,
        RECOMMENDED_SEARCH_DISPATCH_BYTES_PER_ITEM,
        RECOMMENDED_SEARCH_DISPATCH_ITERATIONS,
        current_total,
        all_total
    );
}

pub(crate) fn run_tab_operations_profile(tab_count: usize, iterations: usize) -> usize {
    with_steady_state_app("tab-operations", |app| {
        install_navigation_workspace(
            app,
            tab_count,
            RECOMMENDED_TAB_OPERATION_VIEWS_PER_TAB,
            RECOMMENDED_TAB_OPERATION_BYTES_PER_BUFFER,
        );
        let tab_order = bouncing_indices(app.tab_manager.tabs.as_slice().len());

        sum_profile_iterations(iterations, || {
            let mut operations = 0;
            for &index in &tab_order {
                crate::app::commands::handle_command(
                    app,
                    AppCommand::Workspace(WorkspaceCommand::ActivateTab { index }),
                );
                operations += 1;
            }

            if app.tab_manager.tabs.as_slice().len() > 2 {
                let last_index = app.tab_manager.tabs.as_slice().len() - 1;
                crate::app::commands::handle_command(
                    app,
                    AppCommand::Workspace(WorkspaceCommand::ReorderTab {
                        from_index: 1,
                        to_index: last_index,
                    }),
                );
                crate::app::commands::handle_command(
                    app,
                    AppCommand::Workspace(WorkspaceCommand::ReorderTab {
                        from_index: last_index,
                        to_index: 1,
                    }),
                );
                operations += 2;
            }

            operations
        })
    })
}

pub(crate) fn run_tab_tile_layout_profile(
    tile_count: usize,
    bytes_per_tile: usize,
    iterations: usize,
) -> usize {
    with_steady_state_app("tab-tile-layout", |app| {
        let split_paths = install_profile_tab(
            app,
            build_balanced_tile_tab(0, tile_count, bytes_per_tile),
            |tab| collect_split_paths(&tab.layout.root_pane),
        );
        let mut ratio_phase = false;

        sum_profile_iterations(iterations, || {
            ratio_phase = !ratio_phase;
            resize_profile_splits(app, &split_paths, ratio_phase) + rebalance_profile_tab(app)
        })
    })
}

pub fn run_tab_strip_frame_profile(tab_count: usize, iterations: usize) -> u128 {
    with_steady_state_app("tab-strip-frame", |app| {
        install_navigation_workspace(app, tab_count, 1, KB);
        let ctx = egui::Context::default();
        prepare_context_before_first_frame(app, &ctx);
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 120.0),
            )),
            ..Default::default()
        };
        (0..iterations)
            .map(|_| {
                let started_at = Instant::now();
                let _ = ctx.run_ui(raw_input.clone(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        crate::app::ui::tab_strip::show_header(ui, app);
                    });
                });
                started_at.elapsed().as_nanos()
            })
            .sum()
    })
}

pub fn run_many_file_lazy_open_profile(paths: &[PathBuf]) -> usize {
    with_isolated_app("many-file-lazy-open", |app| {
        crate::app::services::file_controller::FileController::open_paths_async(
            app,
            paths.to_vec(),
        );
        let finished = app.wait_for_background_io_idle_timeout(MANY_FILE_OPEN_TIMEOUT);
        let installed = installed_file_count(app);
        assert!(
            finished,
            "many-file lazy open timed out after {} s with {installed} of {} files installed",
            MANY_FILE_OPEN_TIMEOUT.as_secs(),
            paths.len()
        );
        assert_eq!(
            installed,
            paths.len(),
            "all requested files must be installed before reporting completion"
        );
        installed
    })
}

pub(crate) fn run_view_navigation_profile(
    view_count: usize,
    bytes_per_buffer: usize,
    iterations: usize,
) -> usize {
    with_steady_state_app("view-navigation", |app| {
        let view_ids = install_profile_tab(
            app,
            build_view_dense_tab(0, view_count, bytes_per_buffer),
            |tab| tab.layout.ordered_view_ids(),
        );

        sum_profile_iterations(iterations, || cycle_profile_views(app, &view_ids))
    })
}

pub(crate) fn run_search_current_app_state_profile(
    file_count: usize,
    bytes_per_file: usize,
    iterations: usize,
) -> usize {
    with_isolated_app("search-current-app-state", |app| {
        let target_match_count = install_profile_tab(
            app,
            build_search_current_scope_tab(file_count, bytes_per_file),
            target_match_count_for_tab,
        );

        run_search_profile_iterations(
            app,
            SearchScope::ActiveWorkspaceTab,
            target_match_count,
            iterations,
        )
    })
}

pub(crate) fn run_search_all_tabs_profile(
    tab_count: usize,
    bytes_per_tab: usize,
    iterations: usize,
) -> usize {
    with_isolated_app("search-all-tabs", |app| {
        let target_match_count = install_search_all_tabs(app, tab_count, bytes_per_tab);
        run_search_profile_iterations(
            app,
            SearchScope::AllOpenTabs,
            target_match_count,
            iterations,
        )
    })
}

pub(crate) fn run_search_dispatch_current_profile(
    file_count: usize,
    bytes_per_file: usize,
    iterations: usize,
) -> usize {
    with_isolated_app("search-dispatch-current", |app| {
        app.tab_manager.tabs.as_mut_slice()[0] =
            build_search_current_scope_tab(file_count, bytes_per_file);
        sum_profile_iterations(iterations, || {
            black_box(search_runtime::profile_build_search_request(
                app,
                SearchScope::ActiveWorkspaceTab,
                PROFILE_QUERY,
            ))
        })
    })
}

pub(crate) fn run_search_dispatch_all_tabs_profile(
    tab_count: usize,
    bytes_per_tab: usize,
    iterations: usize,
) -> usize {
    with_isolated_app("search-dispatch-all", |app| {
        let _ = install_search_all_tabs(app, tab_count, bytes_per_tab);

        sum_profile_iterations(iterations, || {
            black_box(search_runtime::profile_build_search_request(
                app,
                SearchScope::AllOpenTabs,
                PROFILE_QUERY,
            ))
        })
    })
}

pub(crate) fn run_split_stress_profile(
    tile_count: usize,
    bytes_per_tile: usize,
    iterations: usize,
) -> usize {
    with_steady_state_app("split-stress", |app| {
        app.tab_manager.tabs.as_mut_slice()[0] =
            build_balanced_tile_tab(0, tile_count, bytes_per_tile);
        let mut axis_seed = 0usize;

        sum_profile_iterations(iterations, || {
            let mut operations = 0usize;
            if let Some(tab) = app.tab_manager.tabs.as_mut_slice().first_mut() {
                let _ = tab.split_active_view(alternating_axis(axis_seed));
                axis_seed = axis_seed.saturating_add(1);
                operations += 1;

                if tab.layout.views.len() > tile_count
                    && let Some(view_id) = tab.layout.views.last().map(|view| view.id)
                {
                    let _ = tab.close_view(view_id);
                    operations += 1;
                }

                operations += rebalance_profile_tab_views(tab);
            }
            operations
        })
    })
}

fn run_search_profile_iterations(
    app: &mut ScratchpadApp,
    scope: SearchScope,
    target_match_count: usize,
    iterations: usize,
) -> usize {
    crate::app::commands::handle_command(app, AppCommand::Search(SearchCommand::Open));
    crate::app::commands::handle_command(
        app,
        AppCommand::Search(SearchCommand::SetSearchScope { scope }),
    );
    crate::app::commands::handle_command(
        app,
        AppCommand::Search(SearchCommand::SetSearchQuery {
            query: PROFILE_RESET_QUERY.to_owned(),
        }),
    );
    wait_for_app_state_search_matches(app, 0);

    sum_profile_iterations(iterations, || {
        crate::app::commands::handle_command(
            app,
            AppCommand::Search(SearchCommand::SetSearchQuery {
                query: PROFILE_QUERY.to_owned(),
            }),
        );
        wait_for_app_state_search_matches(app, target_match_count);
        let match_count = app.state.search_state.match_count();

        crate::app::commands::handle_command(
            app,
            AppCommand::Search(SearchCommand::SetSearchQuery {
                query: PROFILE_RESET_QUERY.to_owned(),
            }),
        );
        wait_for_app_state_search_matches(app, 0);

        match_count
    })
}
