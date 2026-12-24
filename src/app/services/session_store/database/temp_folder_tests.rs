//! Saving while the folder for temporary files cannot be used. The folder is
//! the environment's, so each case runs in a process of its own.
use super::{
    Database, ReadScope,
    test_fixture::{committed, exec, request, tab, texts},
};
use crate::app::services::session_store::CapturedClosedTab;
use futures_lite::future::block_on;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

const ROOT: &str = "SCRATCHPAD_TEST_ROOT";

/// Runs `case` in another process that has `root/temporary` as its folder for
/// temporary files. `name` is the calling test's.
fn with_temporary_folder(name: &str, prepare: fn(&Path), case: fn(PathBuf)) {
    if let Some(root) = std::env::var_os(ROOT) {
        case(root.into());
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let temporary = root.path().join("temporary");
    prepare(&temporary);
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "--nocapture"])
        .arg(format!(
            "{}::{name}",
            module_path!().split_once("::").unwrap().1
        ))
        .env(ROOT, root.path())
        .envs(["TMPDIR", "TMP", "TEMP"].map(|name| (name, &temporary)))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && said.contains("1 passed"),
        "{said}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_session_is_saved_and_read_without_a_folder_for_temporary_files() {
    with_temporary_folder(
        "a_session_is_saved_and_read_without_a_folder_for_temporary_files",
        |_| (),
        |root| {
            assert!(tempfile::tempdir().is_err(), "no such folder");
            block_on(async {
                let mut db = Database::open(&root).await.unwrap();
                let tabs = [tab("first"), tab("second")];
                db.persist(request(&tabs), 1).await.unwrap();
                let mut closing = request(&tabs[..1]);
                let closed = CapturedClosedTab::capture(&tabs[1], None);
                let token = closed.token.clone();
                closing.closed_tabs.push(closed);
                db.persist(closing, 2).await.unwrap();
                db.read_closed_tab(&token).await.unwrap();
                let texts = texts(&mut db, ReadScope::All).await;
                assert_eq!(texts.into_values().collect::<Vec<_>>(), ["first"]);
            });
        },
    );
}

/// Lets nothing be written to the folder, or everything again.
#[cfg(unix)]
fn set_writable(folder: &Path, writable: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if writable { 0o700 } else { 0o500 };
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// The database's temporary files stand in here for any read that the disk
/// refuses for a while.
#[cfg(unix)]
#[test]
fn reads_that_the_disk_refuses_for_a_while_do_not_end_saving() {
    with_temporary_folder(
        "reads_that_the_disk_refuses_for_a_while_do_not_end_saving",
        |temporary| std::fs::create_dir(temporary).unwrap(),
        |root| {
            let temporary = root.join("temporary");
            block_on(async {
                let mut db = Database::open(&root).await.unwrap();
                let tabs = [tab("saved")];
                db.persist(request(&tabs), 1).await.unwrap();
                exec(&db, "PRAGMA temp_store=FILE").await;

                set_writable(&temporary, false);
                let refused = db.persist(request(&[tab("lost?")]), 2).await;
                assert_eq!(refused.unwrap_err().kind(), ErrorKind::PermissionDenied);
                assert_eq!(db.blocked, None, "after a save");
                let refused = db.load(ReadScope::All).await.err().unwrap();
                assert_eq!(refused.kind(), ErrorKind::PermissionDenied);
                assert_eq!(db.blocked, None, "after a load");

                set_writable(&temporary, true);
                let before = texts(&mut db, ReadScope::All).await;
                assert_eq!(before.into_values().collect::<Vec<_>>(), ["saved"]);
                db.persist(request(&[tab("saved later")]), 3).await.unwrap();
                let after = texts(&mut db, ReadScope::All).await;
                assert_eq!(after.into_values().collect::<Vec<_>>(), ["saved later"]);
            });
        },
    );
}

#[test]
fn only_a_disk_that_refuses_for_a_while_leaves_the_store_open() {
    block_on(async {
        let (_root, mut db, _, _) = committed("text").await;
        for kind in [
            ErrorKind::StorageFull,
            ErrorKind::QuotaExceeded,
            ErrorKind::ReadOnlyFilesystem,
            ErrorKind::PermissionDenied,
            ErrorKind::OutOfMemory,
        ] {
            db.block_unless_passing(&kind.into());
            assert_eq!(db.blocked, None, "{kind}");
        }
        exec(&db, "BEGIN IMMEDIATE").await;
        db.block_unless_passing(&ErrorKind::StorageFull.into());
        assert!(db.blocked.is_some(), "a transaction was left open");
        exec(&db, "ROLLBACK").await;
        for kind in [
            ErrorKind::InvalidData,
            ErrorKind::NotFound,
            ErrorKind::Other,
        ] {
            db.blocked = None;
            db.block_unless_passing(&kind.into());
            assert!(db.blocked.is_some(), "{kind}");
        }
    });
}

/// Until damaged text is set aside, a save could replace it.
#[test]
fn damage_that_cannot_be_set_aside_blocks_the_store_whatever_the_cause() {
    block_on(async {
        let (_root, mut db, tabs, id) = committed("important").await;
        exec(&db, "UPDATE document_pieces SET body=x'00'").await;
        exec(&db, "CREATE TRIGGER refuse BEFORE INSERT ON quarantine BEGIN SELECT RAISE(ABORT, 'no'); END;").await;
        let damage = super::quarantine::damaged(&id, "unreadable");
        let metadata = request(&tabs).tabs.remove(0).session_tab;
        assert!(db.protect_damaged(&damage, &[metadata]).await.is_err());
        assert!(db.blocked.is_some());
    });
}
