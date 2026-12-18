use super::{BufferState, FileController, SavedBufferFixture, wait_for_background_io};
use crate::app::{
    app_state::{PendingReloadBufferAction, PendingReloadMode},
    services::background_io::LoadedPathResult,
};
use Delivered::{Empty, Error, Extra, One, WrongPath};
use Meanwhile::{AnchorOnly, Close, Edit, NewBaseline, Nothing, Rename};

/// What happens to the buffer between queuing a reload and its result.
#[derive(Clone, Copy, Debug)]
enum Meanwhile {
    Nothing,
    /// A new anchor: the tree's generation, not its text.
    AnchorOnly,
    /// Its text replaced, left dirty or not.
    Edit(bool),
    Rename,
    /// Its tab closed.
    Close,
    /// Its disk baseline forgotten.
    NewBaseline,
}

/// The results the reload delivers.
#[derive(Clone, Copy, Debug)]
enum Delivered {
    /// The requested path, read.
    One,
    Error,
    WrongPath,
    Empty,
    Extra,
}

/// The buffer's text afterwards; `None` when its tab was closed.
const CASES: [(&str, Meanwhile, Delivered, Option<&str>); 11] = [
    ("success", Nothing, One, Some("disk")),
    ("anchor-only", AnchorOnly, One, Some("disk")),
    ("edit", Edit(true), One, Some("new edit")),
    ("edit-then-clean", Edit(false), One, Some("new edit")),
    ("rename", Rename, One, Some("memory")),
    ("closed", Close, One, None),
    ("new-baseline", NewBaseline, One, Some("memory")),
    ("error", Nothing, Error, Some("memory")),
    ("wrong-path", Nothing, WrongPath, Some("memory")),
    ("empty", Nothing, Empty, Some("memory")),
    ("extra", Nothing, Extra, Some("memory")),
];

/// Makes `change` to the fixture's buffer (or its tab).
fn happen(fixture: &mut SavedBufferFixture, change: Meanwhile) {
    let renamed = fixture.path.with_extension("renamed");
    let buffer = fixture.buffer_mut();
    match change {
        Meanwhile::Nothing => {}
        Meanwhile::AnchorOnly => {
            let snapshot = buffer.document_snapshot();
            let tree = buffer.document_mut().piece_tree_mut();
            tree.create_anchor(0, crate::app::domain::AnchorBias::Left);
            assert_eq!(tree.generation(), snapshot.revision());
        }
        Meanwhile::Edit(dirty) => {
            buffer.replace_text("new edit".into());
            buffer.is_dirty = dirty;
        }
        Meanwhile::Rename => buffer.set_path(Some(renamed)),
        Meanwhile::NewBaseline => buffer.disk_state = None,
        Meanwhile::Close => fixture.app.tab_manager.set_tabs(Vec::new(), 0),
    }
}

/// The load results `delivered` makes of a read of the fixture's file.
fn deliver(
    fixture: &SavedBufferFixture,
    action: &PendingReloadBufferAction,
    delivered: Delivered,
) -> Vec<LoadedPathResult> {
    let result = |path: std::path::PathBuf, read: bool| LoadedPathResult {
        missing: false,
        retained_tab: None,
        path,
        disk_state: action.previous_disk_state.clone(),
        result: if read {
            let text = "disk".into();
            Ok(BufferState::new(
                "tracked.txt".into(),
                text,
                Some(fixture.path.clone()),
            ))
        } else {
            Err("read failed".into())
        },
    };
    let path = fixture.path.clone();
    match delivered {
        Delivered::One => vec![result(path, true)],
        Delivered::Error => vec![result(path, false)],
        Delivered::WrongPath => vec![result(path.with_extension("wrong"), true)],
        Delivered::Empty => vec![],
        Delivered::Extra => vec![result(path.clone(), true), result(path, true)],
    }
}

/// A reload result replaces a buffer only when it is the requested file's
/// one result and the buffer is unchanged since the request: 11 cases in
/// each of the three reload modes.
#[test]
fn pending_loads_only_replace_the_requested_unchanged_buffer() {
    for mode in [
        PendingReloadMode::ExplicitReload,
        PendingReloadMode::ObserveDiskChange,
        PendingReloadMode::ReopenWithEncoding,
    ] {
        for (case, meanwhile, delivered, expected) in CASES {
            let context = format!("{mode:?}/{case}");
            let mut fixture = SavedBufferFixture::new("tracked.txt", "disk", "memory");
            let action = PendingReloadBufferAction::new(fixture.buffer_mut(), mode).unwrap();
            happen(&mut fixture, meanwhile);
            let results = deliver(&fixture, &action, delivered);
            let id = action.buffer_id;
            FileController::apply_async_reload_buffer_result(&mut fixture.app, action, results);
            let tabs = fixture.app.tab_manager.tabs.as_slice();
            let Some(expected) = expected else {
                assert!(
                    tabs.iter().all(|tab| tab.buffer_by_id(id).is_none()),
                    "{context}"
                );
                continue;
            };
            assert_eq!(fixture.buffer().text(), expected, "{context}");
            if case == "success" {
                assert!(!fixture.buffer().is_dirty, "{context}");
            }
            assert_eq!(fixture.disk(), "disk", "{context}");
        }
    }
}

#[test]
fn queued_reload_and_encoding_reopen_preserve_intervening_edits() {
    for encoding in [false, true] {
        for edit in [false, true] {
            let mut fixture = SavedBufferFixture::new("tracked.txt", "disk", "memory");
            let queue = |app: &mut super::ScratchpadApp| {
                if encoding {
                    FileController::reopen_buffer_with_encoding(app, 0, "UTF-8")
                } else {
                    FileController::reload_buffer_from_disk(app, 0)
                }
            };
            assert!(queue(&mut fixture.app));
            assert!(queue(&mut fixture.app), "pending request is deduplicated");
            if edit {
                let buffer = fixture.buffer_mut();
                buffer.replace_text("new edit".into());
                buffer.is_dirty = true;
            }
            wait_for_background_io(&mut fixture.app);
            let buffer = fixture.buffer();
            assert_eq!(buffer.text(), if edit { "new edit" } else { "disk" });
            assert_eq!(buffer.is_dirty, edit);
        }
    }
}

#[test]
fn reopening_unchanged_bytes_with_encoding_records_a_load_instead_of_external_changes() {
    use crate::app::{domain::buffer::PieceSource, services::file_service::FileService};
    let mut f = SavedBufferFixture::new("encoded.txt", "", "");
    std::fs::write(&f.path, [b'c', b'a', b'f', 0xe9]).unwrap();
    let content = FileService::read_file_with_encoding(&f.path, "UTF-8").unwrap();
    let buffer = FileService::build_buffer_from_file_content(
        &f.path,
        content,
        FileService::read_disk_state(&f.path).ok(),
    );
    f.app
        .tab_manager
        .set_tabs(vec![crate::app::domain::WorkspaceTab::new(buffer)], 0);
    let previous = f.buffer().text();
    assert_ne!(previous, "café");
    assert!(FileController::reopen_buffer_with_encoding(
        &mut f.app,
        0,
        "windows-1252"
    ));
    wait_for_background_io(&mut f.app);
    let buffer = f.buffer();
    assert_eq!(buffer.text(), "café");
    assert_eq!(
        buffer.document().history_entries().last().unwrap().source,
        PieceSource::Load
    );
    let mut document = buffer.document().clone();
    document.undo_last_operation().unwrap();
    assert_eq!(document.extract_text(), previous);
}
