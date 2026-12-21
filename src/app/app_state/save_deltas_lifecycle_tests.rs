//! The marks of a shown file through the rest of its life: reload, reopen
//! with another encoding, Save As, rename, forgetting history, a missing or
//! unreadable file, a cold session tab, two panes and the setting. Each case
//! is a list of steps and what the strip shows after each.
use super::Fixture;
use crate::app::app_state::save_deltas::LineChanges;
use crate::app::app_state::test_support::{
    disk_buffer, split_tab, test_app_with_tabs, wait_for_background_io,
};
use crate::app::domain::SplitAxis;
use crate::app::services::file_controller::FileController;
use crate::app::services::file_service::FileService;
use std::time::Instant;

type Shown = Option<(&'static [(usize, usize)], LineChanges)>;
type Step = (&'static str, fn(&mut Fixture), Shown);
/// A case: its label, the fixture it starts from and its steps.
type Case = (&'static str, fn() -> Fixture, &'static [Step]);

const UNMARKED: Shown = Some((&[], LineChanges::Unsaved));
const LINE_1: Shown = Some((&[(1, 1)], LineChanges::Unsaved));
/// The tracker's runs after [`edit_and_undo_the_last_line`] with no
/// comparison: the undone line stays marked (they may mark more, never less).
const UNCOMPARED: Shown = Some((&[(1, 2)], LineChanges::Unsaved));

/// `steps` in turn on `f`, each followed by a check of what is shown.
fn check(case: &str, mut f: Fixture, steps: &[Step]) {
    for (label, step, shown) in steps {
        step(&mut f);
        let expected = shown.map(|(runs, kind)| (runs.to_vec(), kind));
        assert_eq!(f.shown(), expected, "{case}: {label}");
    }
}

/// A file of three lines whose second line was edited and compared.
fn edited() -> Fixture {
    let mut f = Fixture::new("a\nb\nc");
    f.frame();
    f.edit(2..3, "B");
    f.frame();
    f
}

/// The last line edited and the edit undone: the tracker wants a
/// comparison, and only one with the right disk text leaves line 2 unmarked.
fn edit_and_undo_the_last_line(f: &mut Fixture) {
    let last = f.buffer().document().piece_tree().len_chars() - 1;
    f.edit(last..last + 1, "C");
    f.undo();
    f.frame();
}

fn settle(f: &mut Fixture) {
    wait_for_background_io(&mut f.app);
    f.frame();
}

#[test]
fn a_file_replaced_or_moved_keeps_marks_that_match_its_disk_file() {
    let cases: [Case; 4] = [
        (
            "explicit reload",
            edited,
            &[(
                "the text is the disk file's",
                |f| {
                    assert!(FileController::reload_buffer_from_disk(&mut f.app, 0));
                    settle(f);
                },
                UNMARKED,
            )],
        ),
        (
            "reopen with another encoding",
            || {
                let mut f = Fixture::new("café\nb\nc");
                f.frame();
                f
            },
            &[
                (
                    "reopened",
                    |f| {
                        let encoding = "windows-1252";
                        assert!(FileController::reopen_buffer_with_encoding(
                            &mut f.app, 0, encoding
                        ));
                        settle(f);
                        assert_eq!(f.buffer().format.encoding_name, encoding);
                    },
                    UNMARKED,
                ),
                (
                    "compared in that encoding",
                    edit_and_undo_the_last_line,
                    UNMARKED,
                ),
            ],
        ),
        (
            "Save As",
            edited,
            &[
                (
                    "saved to another file",
                    |f| {
                        let path = f.path.with_file_name("copy.txt");
                        assert!(FileController::save_as_for_test(&mut f.app, 0, path));
                        settle(f);
                    },
                    UNMARKED,
                ),
                (
                    "compared with that file",
                    edit_and_undo_the_last_line,
                    UNMARKED,
                ),
            ],
        ),
        (
            "rename",
            edited,
            &[
                (
                    "renamed",
                    |f| {
                        assert!(FileController::rename_tab(&mut f.app, 0, "renamed.txt"));
                        settle(f);
                    },
                    LINE_1,
                ),
                (
                    "compared with the renamed file",
                    edit_and_undo_the_last_line,
                    LINE_1,
                ),
            ],
        ),
    ];
    for (case, start, steps) in cases {
        check(case, start(), steps);
    }
}

#[test]
fn history_forgotten_or_a_file_gone_keeps_the_marks() {
    let cases: [(&str, &[Step]); 3] = [
        (
            "forget history",
            &[
                (
                    "at once",
                    |f| {
                        let id = f.buffer().id;
                        let app = &mut f.app;
                        assert!(
                            crate::app::app_state::workspace::mutation::clear_text_history(
                                app,
                                &[id]
                            )
                        );
                        f.app.visit_save_deltas(Instant::now());
                    },
                    LINE_1,
                ),
                ("after a comparison", Fixture::frame, LINE_1),
            ],
        ),
        (
            "missing file",
            &[
                (
                    "removed",
                    |f| {
                        std::fs::remove_file(&f.path).unwrap();
                        FileController::refresh_active_buffer_disk_state(&mut f.app);
                        settle(f);
                    },
                    LINE_1,
                ),
                (
                    "the comparison fails",
                    |f| {
                        edit_and_undo_the_last_line(f);
                        f.send();
                        assert_eq!(f.lane.turn().len(), 0, "missing file: not asked again");
                    },
                    UNCOMPARED,
                ),
            ],
        ),
        (
            "unreadable file",
            &[(
                "the comparison fails",
                |f| {
                    make_unreadable(&f.path);
                    edit_and_undo_the_last_line(f);
                    f.send();
                    assert_eq!(f.lane.turn().len(), 0, "unreadable: not asked again");
                },
                UNCOMPARED,
            )],
        ),
    ];
    for (case, steps) in cases {
        if case == "unreadable file" && !cfg!(unix) {
            continue;
        }
        check(case, edited(), steps);
    }
}

#[cfg(unix)]
fn make_unreadable(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).unwrap();
}

#[cfg(not(unix))]
fn make_unreadable(_: &std::path::Path) {}

#[test]
fn a_cold_session_tab_is_compared_only_once_its_text_is_loaded() {
    let mut f = Fixture::new("a\nb\nc");
    let mut buffer = f.buffer().clone();
    buffer.document_mut().replace_text("a\nB\nc".into());
    buffer.is_dirty = true;
    let tab = crate::app::domain::WorkspaceTab::new(buffer);
    let store = f.app.state.persistence.session_store.clone();
    store
        .persist(std::slice::from_ref(&tab), 0, 14.0, false)
        .unwrap();
    let cold = crate::app::services::session_store::cold_tab_from_workspace_tab(&tab);
    let disk = FileService::read_disk_state(&f.path).ok();
    let mut shell = FileService::build_cold_file_shell(&f.path, disk);
    shell.is_dirty = true;
    let shell = crate::app::domain::WorkspaceTab::new(shell);
    f.app.tab_manager.set_tabs(vec![shell], 0);
    f.app.tab_manager.set_cold_session_tab(0, cold);

    f.send();
    assert_eq!(
        f.lane.turn().len(),
        0,
        "a shell's empty text is not compared"
    );
    assert_eq!(f.shown(), None, "nothing shown for a shell");
    assert!(f.app.hydrate_tab_if_needed(0));
    f.frame();
    assert_eq!(
        f.shown(),
        LINE_1.map(|(runs, kind)| (runs.to_vec(), kind)),
        "loaded: compared"
    );
}

#[test]
fn two_panes_on_one_document_send_one_comparison_and_show_the_same_marks() {
    let mut f = edited();
    let tab = f.app.tab_manager.active_tab_mut().unwrap();
    let first = tab.layout.active_view_id();
    let second = tab.split_active_view(SplitAxis::Vertical).unwrap();
    edit_and_undo_the_last_line(&mut f);
    f.send();
    assert_eq!(
        f.lane.turn().len(),
        0,
        "the comparison was the frame's only one"
    );
    let tab = f.app.tab_manager.active_tab().unwrap();
    let buffers = [first, second].map(|view| tab.buffer_for_view(view).unwrap().id);
    assert_eq!(buffers[0], buffers[1], "one document in both panes");
    assert_eq!(f.shown(), Some((vec![(1, 1)], LineChanges::Unsaved)));
}

#[test]
fn the_setting_turned_off_and_on_stops_and_restarts_every_shown_document() {
    let set = crate::app::app_state::settings_controller::set_show_unsaved_changes;
    let mut f = two_files_side_by_side();
    f.frame();
    set(&mut f.app, false);
    edit_every_document(&mut f);
    f.send();
    assert_eq!(tab_marks(&f), [None, None], "off: no tracker");
    assert_eq!(f.lane.turn().len(), 0, "off: nothing compared");
    set(&mut f.app, true);
    f.send();
    for _ in 0..2 {
        for result in f.lane.turn() {
            f.app.apply_background_io_result(result);
        }
    }
    assert_eq!(
        tab_marks(&f),
        [Some(vec![(1, 1)]), Some(vec![(1, 1)])],
        "on: both shown documents compared"
    );
}

/// Two files of three lines on disk, open side by side in one tab.
fn two_files_side_by_side() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let paths = ["one.txt", "two.txt"].map(|name| directory.path().join(name));
    for path in &paths {
        std::fs::write(path, "a\nb\nc").unwrap();
    }
    let (tab, _) = split_tab(
        disk_buffer(&paths[0], "a\nb\nc"),
        disk_buffer(&paths[1], "a\nb\nc"),
    );
    let app = test_app_with_tabs(directory.path(), vec![tab]);
    Fixture::with_app(directory, paths[0].clone(), app)
}

/// Every document of the active tab with its second line changed.
fn edit_every_document(f: &mut Fixture) {
    let tab = f.app.tab_manager.active_tab_mut().unwrap();
    for buffer in tab.buffers_mut() {
        buffer.document_mut().replace_text("a\nB\nc".into());
        buffer.is_dirty = true;
    }
}

/// The tracker's runs (start, length) of each document of the active tab;
/// `None` for a document without a tracker.
fn tab_marks(f: &Fixture) -> Vec<Option<Vec<(usize, usize)>>> {
    let tab = f.app.tab_manager.active_tab().unwrap();
    tab.buffers()
        .map(|buffer| {
            let runs = buffer.document().save_delta_runs()?;
            Some(runs.iter().map(|run| (run.start, run.len)).collect())
        })
        .collect()
}
