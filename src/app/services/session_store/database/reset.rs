//! Explicit fresh start with private backup readers and atomic live-reference rebinding.
use super::{DatabaseWorker, create_private_directory, error, private_file};
use crate::app::services::chunk_store::{ChunkStoreHandle, Rebind};
use crate::app::services::session_store::SessionPersistRequest;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

const SESSION_FILES: [&str; 5] = [
    "session.db",
    "session.db-wal",
    "session.db-shm",
    "session.db-tshm",
    "session.db-journal",
];

#[derive(Debug)]
struct BackupRemovalError {
    cause: io::Error,
    backup: PathBuf,
}
impl std::fmt::Display for BackupRemovalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Could not move the previous session: {}. Backup retained at {}. No new session was created.",
            self.cause,
            self.backup.display()
        )
    }
}
impl std::error::Error for BackupRemovalError {}

pub(in crate::app::services::session_store) fn start_new_session(
    root: &Path,
    worker: Option<&DatabaseWorker>,
    mut request: SessionPersistRequest,
) -> io::Result<(DatabaseWorker, PathBuf)> {
    if let Some(worker) = worker
        && request.all_tabs().any(|tab| tab.preserve_existing)
    {
        request = worker.prepare_reset_request(request)?;
    }
    let old = worker.map(DatabaseWorker::chunk_store);
    let previous_path = old.as_ref().and_then(|store| store.epoch().path());
    let ownership = acquire_root(root, worker, old.as_ref())?;
    let live_path = root.join("session.db");
    let backup = match backup_session_files(root, &std::env::temp_dir()) {
        Ok(backup) => backup,
        Err(cause) => {
            keep_old_readers(old.as_ref(), previous_path.as_deref(), &live_path, &cause);
            return Err(cause);
        }
    };
    if let Some(old) = &old {
        let path = previous_path
            .filter(|path| *path != live_path)
            .unwrap_or_else(|| backup.join("session.db"));
        old.epoch().reopen(&path)?;
    }
    open_replacement(root, ownership, old.as_ref(), request)
        .map(|worker| (worker, backup.clone()))
        .map_err(|cause| {
            error(format!(
                "Could not create the new session: {cause}. Previous session backup: {}. Temporary-file cleanup may delete this backup.",
                backup.display()
            ))
        })
}

/// Takes the session lock: from the running worker, or directly on a new root.
fn acquire_root(
    root: &Path,
    worker: Option<&DatabaseWorker>,
    old: Option<&ChunkStoreHandle>,
) -> io::Result<File> {
    if let Some(worker) = worker {
        take_over(root, worker, old)
    } else {
        create_private_directory(root)?;
        lock_root(root)
    }
}

/// After a failed backup, keeps old readers working: from the retained backup
/// if the live file moved, otherwise from their previous path.
fn keep_old_readers(
    old: Option<&ChunkStoreHandle>,
    previous_path: Option<&Path>,
    live_path: &Path,
    cause: &io::Error,
) {
    if let Some(old) = old
        && let Some(path) = previous_path
    {
        let retained = cause
            .get_ref()
            .and_then(|cause| cause.downcast_ref::<BackupRemovalError>())
            .map(|failure| failure.backup.join("session.db"));
        let path = match &retained {
            Some(retained) if path == live_path => retained,
            _ => path,
        };
        let _ = old.epoch().reopen(path);
    }
}

fn lock_root(root: &Path) -> io::Result<File> {
    let ownership = private_file(&root.join("session.db.lock"))?;
    ownership.try_lock().map_err(error)?;
    Ok(ownership)
}

/// Takes the session lock from the running worker. A blocked worker that cannot
/// hand it over cleanly is bypassed by locking the root directly.
fn take_over(
    root: &Path,
    worker: &DatabaseWorker,
    old: Option<&ChunkStoreHandle>,
) -> io::Result<File> {
    match worker.close_for_replacement() {
        Ok(file) => Ok(file),
        Err(cause) if !worker.writes_blocked() => Err(cause),
        Err(_) => {
            let file = lock_root(root)?;
            if let Some(old) = old {
                old.close_readers();
            }
            Ok(file)
        }
    }
}

/// Opens the new database, rebinds live text into it and commits the request.
fn open_replacement(
    root: &Path,
    ownership: File,
    old: Option<&ChunkStoreHandle>,
    mut request: SessionPersistRequest,
) -> io::Result<DatabaseWorker> {
    let worker = DatabaseWorker::open_owned(root.to_owned(), ownership)?;
    let mut copy = Rebind::new(worker.chunk_store());
    if let Some(old) = old {
        copy.copy_live(old)?;
    }
    request.copy_to_store(&mut copy)?;
    worker.call(move |db| {
        let generation = request.generation;
        futures_lite::future::block_on(db.persist(request, generation)).map(|_| ())
    })?;
    copy.publish()?;
    Ok(worker)
}

fn backup_session_files(root: &Path, temporary_root: &Path) -> io::Result<PathBuf> {
    backup_session_files_with_remove(root, temporary_root, |path| fs::remove_file(path))
}

fn backup_session_files_with_remove(
    root: &Path,
    temporary_root: &Path,
    remove: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let backup = tempfile::Builder::new()
        .prefix("scratchpad-session-backup-")
        .tempdir_in(temporary_root)?;
    create_private_directory(backup.path())?;
    let mut copied = Vec::new();
    // Copy and sync the complete set before removing any source. This also
    // handles temporary storage on a different filesystem from the session.
    for name in SESSION_FILES {
        if copy_session_file(root, backup.path(), name)? {
            copied.push(name);
        }
    }
    #[cfg(unix)]
    fs::File::open(backup.path())?.sync_all()?;
    // Do not delete on app exit: leave this private backup to OS temp cleanup.
    let backup = backup.keep();
    for name in copied {
        // Remove the main file first: a failed removal must leave its WAL intact.
        remove(&root.join(name)).map_err(|cause| {
            io::Error::other(BackupRemovalError {
                cause,
                backup: backup.clone(),
            })
        })?;
    }
    Ok(backup)
}

/// Copies `name` from `root` into the backup directory and syncs the copy.
/// Returns false when the file does not exist; anything but a regular file is
/// an error.
fn copy_session_file(root: &Path, backup: &Path, name: &str) -> io::Result<bool> {
    let source = root.join(name);
    match fs::symlink_metadata(&source) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => return Err(error(format!("{} is not a regular file", source.display()))),
        Err(cause) if cause.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(cause) => return Err(cause),
    }
    let destination = backup.join(name);
    fs::copy(source, &destination)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&destination, fs::Permissions::from_mode(0o600))?;
    }
    private_file(&destination)?.sync_all()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::{SESSION_FILES, backup_session_files, error, fs};

    #[test]
    fn failed_removals_retain_a_complete_backup_and_preserve_wal_until_main_is_removed() {
        for failed in ["session.db", "session.db-wal"] {
            let root = tempfile::tempdir().unwrap();
            let temporary = tempfile::tempdir().unwrap();
            for name in SESSION_FILES {
                fs::write(root.path().join(name), name).unwrap();
            }
            let cause =
                super::backup_session_files_with_remove(root.path(), temporary.path(), |path| {
                    if path.file_name().unwrap() == failed {
                        Err(std::io::Error::new(
                            std::io::ErrorKind::PermissionDenied,
                            "injected removal failure",
                        ))
                    } else {
                        fs::remove_file(path)
                    }
                })
                .unwrap_err();
            let retained = cause
                .get_ref()
                .unwrap()
                .downcast_ref::<super::BackupRemovalError>()
                .unwrap();
            for name in SESSION_FILES {
                assert_eq!(
                    fs::read_to_string(retained.backup.join(name)).unwrap(),
                    name
                );
            }
            assert_eq!(
                root.path().join("session.db").exists(),
                failed == "session.db"
            );
            assert_eq!(
                fs::read_to_string(root.path().join("session.db-wal")).unwrap(),
                "session.db-wal"
            );
        }
    }

    #[test]
    fn moves_database_and_sidecars_but_leaves_other_files() {
        let root = tempfile::tempdir().unwrap();
        let temporary = tempfile::tempdir().unwrap();
        for name in SESSION_FILES {
            fs::write(root.path().join(name), name).unwrap();
        }
        fs::write(root.path().join("settings.toml"), "settings").unwrap();
        let backup = backup_session_files(root.path(), temporary.path()).unwrap();
        for name in SESSION_FILES {
            assert_eq!(fs::read_to_string(backup.join(name)).unwrap(), name);
            assert!(!root.path().join(name).exists());
        }
        assert!(root.path().join("settings.toml").exists());
    }

    #[test]
    fn incomplete_backup_does_not_remove_any_source() {
        let root = tempfile::tempdir().unwrap();
        let temporary = tempfile::tempdir().unwrap();
        fs::write(root.path().join("session.db-wal"), "journal").unwrap();
        fs::create_dir(root.path().join("session.db")).unwrap();
        assert!(backup_session_files(root.path(), temporary.path()).is_err());
        assert_eq!(
            fs::read_to_string(root.path().join("session.db-wal")).unwrap(),
            "journal"
        );
        assert_eq!(fs::read_dir(temporary.path()).unwrap().count(), 0);
    }

    #[test]
    fn newer_session_is_backed_up_and_replaced_only_on_request() {
        use super::super::test_fixture::{request, tab};
        use crate::app::services::session_store::SessionStore;
        let root = tempfile::tempdir().unwrap();
        let store = SessionStore::new(root.path().to_owned());
        store.persist(&[tab("old text")], 0, 16.0, false).unwrap();
        store
            .worker()
            .unwrap()
            .call(|db| {
                futures_lite::future::block_on(async {
                    db.conn
                        .execute("PRAGMA user_version=999", ())
                        .await
                        .map_err(error)?;
                    db.checkpoint().await
                })
            })
            .unwrap();
        drop(store);
        let previous = fs::read(root.path().join("session.db")).unwrap();
        let mut store = SessionStore::new(root.path().to_owned());
        assert!(store.load().is_err());
        assert_eq!(fs::read(root.path().join("session.db")).unwrap(), previous);
        let backup = store
            .start_new_session(request(&[tab("fresh text")]))
            .unwrap();
        assert_eq!(fs::read(backup.join("session.db")).unwrap(), previous);
        assert_eq!(
            store.load().unwrap().unwrap().tabs[0]
                .active_buffer()
                .text(),
            "fresh text"
        );
        drop(store);
        assert_eq!(
            SessionStore::new(root.path().to_owned())
                .load()
                .unwrap()
                .unwrap()
                .tabs[0]
                .active_buffer()
                .text(),
            "fresh text"
        );
        fs::remove_dir_all(backup).unwrap();
    }

    #[test]
    fn replacing_an_open_store_retires_stale_clones_and_retains_ownership() {
        use super::super::test_fixture::{request, tab};
        use crate::app::services::session_store::SessionStore;
        let root = tempfile::tempdir().unwrap();
        let mut store = SessionStore::new(root.path().to_owned());
        store.persist(&[tab("old text")], 0, 16.0, false).unwrap();
        let stale = store.clone();
        let backup = store
            .start_new_session(request(&[tab("new text")]))
            .unwrap();
        assert!(stale.persist(&[tab("stale text")], 0, 16.0, false).is_err());
        assert!(futures_lite::future::block_on(super::super::Database::open(root.path())).is_err());
        assert_eq!(
            store.load().unwrap().unwrap().tabs[0]
                .active_buffer()
                .text(),
            "new text"
        );
        // The closed original database and WAL can still be opened as a pair.
        let saved = SessionStore::new(backup.clone());
        assert_eq!(
            saved.load().unwrap().unwrap().tabs[0]
                .active_buffer()
                .text(),
            "old text"
        );
        drop(saved);
        fs::remove_dir_all(backup).unwrap();
    }

    #[test]
    fn another_owner_prevents_reset() {
        use super::super::test_fixture::{request, tab};
        use crate::app::services::session_store::SessionStore;
        let root = tempfile::tempdir().unwrap();
        let owner = SessionStore::new(root.path().to_owned());
        owner.persist(&[tab("keep")], 0, 16.0, false).unwrap();
        let mut other = SessionStore::new(root.path().to_owned());
        assert!(other.load().is_err());
        assert!(other.start_new_session(request(&[tab("replace")])).is_err());
        assert_eq!(
            owner.load().unwrap().unwrap().tabs[0]
                .active_buffer()
                .text(),
            "keep"
        );
    }
}

#[cfg(test)]
mod live_text_tests {
    use super::fs;
    use crate::app::domain::{BufferState, CursorRange, WorkspaceTab};
    use crate::app::services::session_store::{SessionPersistRequest, SessionStore};
    #[test]
    fn reset_rebinds_large_live_and_history_only_chunks_and_keeps_old_clones_readable() {
        let root = tempfile::tempdir().unwrap();
        let mut session = SessionStore::new(root.path().to_owned());
        let store = session.chunk_store_handle().unwrap();
        let mut tab = WorkspaceTab::new(BufferState::new("live".into(), "base".into(), None));
        tab.active_buffer_mut()
            .document_mut()
            .bind_store(store.clone())
            .unwrap();
        let text = format!(
            "λ🦀{}",
            tab.active_buffer().document().preferred_line_ending_str()
        )
        .repeat(100_000);
        tab.active_buffer_mut()
            .document_mut()
            .replace_char_ranges_with_undo(
                &[(0..0, text.clone())],
                CursorRange::default(),
                CursorRange::default(),
            )
            .unwrap();
        session
            .persist(std::slice::from_ref(&tab), 0, 14., false)
            .unwrap();
        let old = tab.clone();
        let old_epoch = store.epoch().id;
        let backup = session
            .start_new_session(SessionPersistRequest::capture(
                std::slice::from_ref(&tab),
                0,
                14.,
                false,
            ))
            .unwrap();
        let fresh = session.chunk_store_handle().unwrap();
        assert_ne!(fresh.epoch().id, old_epoch);
        tab.active_buffer_mut()
            .document_mut()
            .bind_store(fresh)
            .unwrap();
        assert_eq!(old.active_buffer().text(), format!("{text}base"));
        let document = tab.active_buffer_mut().document_mut();
        document.undo_last_operation().unwrap();
        assert_eq!(document.extract_text(), "base");
        document.redo_last_operation().unwrap();
        assert_eq!(document.extract_text(), format!("{text}base"));
        session
            .persist(std::slice::from_ref(&tab), 0, 14., false)
            .unwrap();
        assert_eq!(
            session.load().unwrap().unwrap().tabs[0]
                .active_buffer()
                .text(),
            format!("{text}base")
        );
        drop(old);
        drop(tab);
        drop(session);
        fs::remove_dir_all(backup).unwrap();
    }
}

#[cfg(test)]
mod retry_tests {
    use super::fs;
    use crate::app::domain::{BufferState, WorkspaceTab};
    use crate::app::services::session_store::{SessionPersistRequest, SessionStore};
    #[test]
    fn failed_backup_keeps_evicted_text_readable_and_reset_can_be_retried() {
        let root = tempfile::tempdir().unwrap();
        let mut session = SessionStore::new(root.path().to_owned());
        let handle = session.chunk_store_handle().unwrap();
        let source = root.path().join("source");
        fs::write(&source, "λ🦀\n".repeat(60_000)).unwrap();
        let (document, _) = crate::app::domain::TextDocument::import_utf8_file(
            &source,
            0,
            &crate::app::services::chunk_store::ImportContext {
                store: Some(handle.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let mut tab = WorkspaceTab::new(BufferState::new("live".into(), String::new(), None));
        *tab.active_buffer_mut().document_mut() = document;
        session
            .persist(std::slice::from_ref(&tab), 0, 14., false)
            .unwrap();
        handle.set_limits(0, 0);
        fs::create_dir(root.path().join("session.db-journal")).unwrap();
        assert!(
            session
                .start_new_session(SessionPersistRequest::capture(
                    std::slice::from_ref(&tab),
                    0,
                    14.,
                    false
                ))
                .is_err()
        );
        assert!(session.storage_unavailable());
        assert!(tab.active_buffer().document().try_content_digest().is_ok());
        fs::remove_dir(root.path().join("session.db-journal")).unwrap();
        let backup = session
            .start_new_session(SessionPersistRequest::capture(
                std::slice::from_ref(&tab),
                0,
                14.,
                false,
            ))
            .unwrap();
        tab.active_buffer_mut()
            .document_mut()
            .bind_store(session.chunk_store_handle().unwrap())
            .unwrap();
        assert_eq!(
            tab.active_buffer().document().try_content_digest().unwrap(),
            blake3::hash(&fs::read(source).unwrap()).to_hex().as_str()
        );
        drop(tab);
        drop(session);
        fs::remove_dir_all(backup).unwrap();
    }
}
