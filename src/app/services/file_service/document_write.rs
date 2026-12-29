#[cfg(target_os = "linux")]
use crate::app::diagnostics;
use crate::app::domain::DiskFileState;
#[cfg(not(target_os = "linux"))]
use crate::app::services::store_io::write_atomic_with;
use std::fs::File;
#[cfg(target_os = "linux")]
use std::fs::{self, OpenOptions};
use std::io;
#[cfg(target_os = "linux")]
use std::io::{Seek, Write};
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;

pub(super) fn write_document_with<F>(path: &Path, write: F) -> io::Result<()>
where
    F: FnOnce(&mut File) -> io::Result<()>,
{
    imp::write_document_with(path, write)
}

/// Writes a file that is to be new: one that is there by then is kept, and
/// the error is `AlreadyExists`.
pub(super) fn write_new_document_with<F>(path: &Path, write: F) -> io::Result<()>
where
    F: FnOnce(&mut File) -> io::Result<()>,
{
    imp::write_new_document_with(path, write)
}

/// What a save expects to find under its path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ExpectedFile {
    /// Whatever is there may be replaced.
    Any,
    /// No file: this is the document's first save.
    Missing,
    /// The file as it was when it was last compared with the document.
    Unchanged(DiskFileState),
}

impl ExpectedFile {
    /// The error is [`changed_on_disk`] if the file is another one by now. A
    /// disk that cannot say is left to the write.
    pub(super) fn check(&self, path: &Path) -> io::Result<()> {
        let Self::Unchanged(expected) = self else {
            return Ok(());
        };
        match super::FileService::read_disk_state(path) {
            Ok(found) if found == *expected => Ok(()),
            Err(error) if error.kind() != io::ErrorKind::NotFound => Ok(()),
            _ => Err(changed_on_disk()),
        }
    }
}

/// Another program made, changed or removed the file before a save got to it.
#[derive(Debug)]
struct ChangedOnDisk;

impl std::fmt::Display for ChangedOnDisk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("another program has changed this file; save again to choose which to keep")
    }
}

impl std::error::Error for ChangedOnDisk {}

fn changed_on_disk() -> io::Error {
    io::Error::new(io::ErrorKind::AlreadyExists, ChangedOnDisk)
}

/// Whether a save stopped because the file was not the expected one.
pub(crate) fn is_changed_on_disk(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(|cause| cause.is::<ChangedOnDisk>())
}

#[cfg(not(target_os = "linux"))]
mod imp {
    use super::{File, Path, changed_on_disk, io, write_atomic_with};

    /// A file made between the look and the write is not noticed here.
    pub(super) fn write_new_document_with<F>(path: &Path, write: F) -> io::Result<()>
    where
        F: FnOnce(&mut File) -> io::Result<()>,
    {
        write_atomic_with(path, |file| {
            write(file)?;
            match std::fs::symlink_metadata(path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error),
                Ok(_) => Err(changed_on_disk()),
            }
        })
    }

    pub(super) fn write_document_with<F>(path: &Path, write: F) -> io::Result<()>
    where
        F: FnOnce(&mut File) -> io::Result<()>,
    {
        write_atomic_with(path, write)
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::super::free_name::rename_to_free_name;
    use super::{
        File, OpenOptions, Path, PathBuf, Seek, Write, changed_on_disk, diagnostics, fs, io,
    };
    use rustix::fs::XattrFlags;
    use std::ffi::{OsStr, OsString};
    use std::mem::DropGuard;
    use std::os::linux::fs::MetadataExt;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    static ARTIFACT_SEQUENCE: AtomicU64 = AtomicU64::new(1);

    pub(super) fn write_document_with<F>(path: &Path, write: F) -> io::Result<()>
    where
        F: FnOnce(&mut File) -> io::Result<()>,
    {
        let target = resolve_write_target(path)?;
        let existing = existing_regular_file(&target)?;
        // It gets the permissions of the file it replaces at the end; until
        // then others may not read what could be private.
        let mode = if existing.is_some() { 0o600 } else { 0o666 };
        let (stage, mut stage_file) = create_artifact(&target, "write", mode)?;

        write_and_sync(&mut stage_file, write)?;
        drop(stage_file);

        let Some((original, metadata)) = existing else {
            fs::rename(stage.as_path(), &target)?;
            sync_parent(&target)?;
            return Ok(());
        };

        if metadata.st_nlink() > 1 {
            return replace_in_place_with_recovery(&target, stage.as_path());
        }

        match prepare_atomic_replacement(stage.as_path(), &original, &metadata) {
            Ok(()) => {
                fs::rename(stage.as_path(), &target)?;
                sync_parent(&target)?;
                Ok(())
            }
            Err(error) => {
                diagnostics::record_warning(
                    "document_atomic_metadata_fallback",
                    Some(&target),
                    "file_service::document_write",
                    format!(
                        "Could not copy all Unix metadata to an atomic replacement; using a recovery-backed in-place save: {error}"
                    ),
                );
                replace_in_place_with_recovery(&target, stage.as_path())
            }
        }
    }

    pub(super) fn write_new_document_with<F>(path: &Path, write: F) -> io::Result<()>
    where
        F: FnOnce(&mut File) -> io::Result<()>,
    {
        let target = resolve_write_target(path)?;
        let (stage, mut stage_file) = create_artifact(&target, "write", 0o666)?;
        write_and_sync(&mut stage_file, write)?;
        drop(stage_file);
        rename_to_free_name(stage.as_path(), &target).map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => changed_on_disk(),
            _ => error,
        })?;
        sync_parent(&target)
    }

    fn resolve_write_target(path: &Path) -> io::Result<PathBuf> {
        match fs::symlink_metadata(path) {
            // Canonicalizing an existing path makes a save through a symlink update
            // its target rather than replacing the link itself.
            Ok(_) => fs::canonicalize(path),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let file_name = path.file_name().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "save path has no file name")
                })?;
                let parent = path
                    .parent()
                    .filter(|parent| !parent.is_empty())
                    .unwrap_or_else(|| Path::new("."));
                Ok(fs::canonicalize(parent)?.join(file_name))
            }
            Err(error) => Err(error),
        }
    }

    fn existing_regular_file(path: &Path) -> io::Result<Option<(File, fs::Metadata)>> {
        match File::open(path) {
            Ok(file) => {
                let metadata = file.metadata()?;
                if !metadata.is_file() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("save target is not a regular file: {}", path.display()),
                    ));
                }
                Ok(Some((file, metadata)))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn write_and_sync<F>(file: &mut File, write: F) -> io::Result<()>
    where
        F: FnOnce(&mut File) -> io::Result<()>,
    {
        write(file)?;
        file.flush()?;
        file.sync_all()
    }

    fn prepare_atomic_replacement(
        stage_path: &Path,
        original: &File,
        metadata: &fs::Metadata,
    ) -> io::Result<()> {
        // chown can clear set-id mode bits, so restore permissions after ownership.
        std::os::unix::fs::chown(stage_path, Some(metadata.st_uid()), Some(metadata.st_gid()))?;
        fs::set_permissions(stage_path, metadata.permissions())?;
        let stage = OpenOptions::new().read(true).write(true).open(stage_path)?;
        copy_extended_attributes(original, &stage)?;
        stage.sync_all()
    }

    fn copy_extended_attributes(original: &File, replacement: &File) -> io::Result<()> {
        for name in extended_attribute_names(original)? {
            let name = OsStr::from_bytes(&name);
            let value = extended_attribute_value(original, name)?;
            rustix::fs::fsetxattr(replacement, name, &value, XattrFlags::empty())?;
        }
        Ok(())
    }

    fn extended_attribute_names(file: &File) -> io::Result<Vec<Vec<u8>>> {
        let required = rustix::fs::flistxattr(file, &mut [] as &mut [u8])?;
        if required == 0 {
            return Ok(Vec::new());
        }

        let mut raw = vec![0_u8; required];
        let used = rustix::fs::flistxattr(file, &mut raw)?;
        raw.truncate(used);
        Ok(raw
            .split(|byte| *byte == 0)
            .filter(|name| !name.is_empty())
            .map(<[u8]>::to_vec)
            .collect())
    }

    fn extended_attribute_value(file: &File, name: &OsStr) -> io::Result<Vec<u8>> {
        let required = rustix::fs::fgetxattr(file, name, &mut [] as &mut [u8])?;
        let mut value = vec![0_u8; required];
        if required > 0 {
            let used = rustix::fs::fgetxattr(file, name, &mut value)?;
            value.truncate(used);
        }
        Ok(value)
    }

    fn replace_in_place_with_recovery(target: &Path, staged: &Path) -> io::Result<()> {
        let (recovery, mut recovery_file) = create_artifact(target, "recovery", 0o600)?;
        overwrite_synced(File::open(target)?, &mut recovery_file)?;
        drop(recovery_file);
        sync_parent(target)?;

        let result = File::open(staged).and_then(|staged| {
            let mut target_file = OpenOptions::new().write(true).open(target)?;
            overwrite_synced(staged, &mut target_file)
        });

        // From here on the recovery copy is either retained or removed explicitly.
        let recovery = DropGuard::dismiss(recovery);
        if let Err(error) = result {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "in-place save failed; recovery copy retained at {}: {error}",
                    recovery.display()
                ),
            ));
        }

        if let Err(error) = fs::remove_file(&recovery) {
            diagnostics::record_io_error_with_details(
                "document_recovery_cleanup",
                Some(target),
                "file_service::document_write",
                &error,
                [("recovery_path", recovery.display().to_string())],
            );
        } else if let Err(error) = sync_parent(target) {
            diagnostics::record_io_error(
                "document_recovery_cleanup_sync",
                Some(target),
                "file_service::document_write",
                &error,
            );
        }

        Ok(())
    }

    /// Copies `source` over `destination` from its start, cuts off what is left
    /// of the old contents and syncs it.
    fn overwrite_synced(mut source: File, destination: &mut File) -> io::Result<()> {
        destination.seek(io::SeekFrom::Start(0))?;
        let written = io::copy(&mut source, destination)?;
        destination.set_len(written)?;
        destination.flush()?;
        destination.sync_all()
    }

    fn create_artifact(target: &Path, label: &str, mode: u32) -> io::Result<(Artifact, File)> {
        let parent = target.parent().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "save target has no parent")
        })?;
        let file_name = target.file_name().unwrap_or_else(|| OsStr::new("document"));

        for _ in 0..128 {
            let sequence = ARTIFACT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let mut artifact_name = OsString::from(".");
            artifact_name.push(file_name);
            artifact_name.push(format!(
                ".scratchpad-{label}-{}-{sequence}",
                std::process::id()
            ));
            let artifact_path = parent.join(artifact_name);
            match OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .mode(mode)
                .open(&artifact_path)
            {
                Ok(file) => return Ok((DropGuard::new(artifact_path, remove_artifact), file)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }

        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not allocate a unique Scratchpad save artifact",
        ))
    }

    fn sync_parent(path: &Path) -> io::Result<()> {
        let Some(parent) = path.parent() else {
            return Ok(());
        };
        File::open(parent)?.sync_all()
    }

    /// A save artifact path that is removed on drop unless the guard is dismissed.
    type Artifact = DropGuard<PathBuf, fn(PathBuf)>;

    fn remove_artifact(path: PathBuf) {
        let _ = fs::remove_file(path);
    }

    #[cfg(test)]
    mod tests {
        use super::{
            File, OsStr, Path, PathBuf, Write, XattrFlags, extended_attribute_value, fs,
            replace_in_place_with_recovery, write_document_with, write_new_document_with,
        };
        use std::os::linux::fs::MetadataExt;
        use std::os::unix::fs::{PermissionsExt, symlink};

        #[test]
        fn a_new_file_replaces_none_that_appears_while_it_is_written() {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("new.txt");
            let error = write_new_document_with(&path, |file| {
                fs::write(&path, b"theirs")?;
                file.write_all(b"mine")
            });
            assert_eq!(error.unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
            assert_eq!(fs::read(&path).unwrap(), b"theirs");

            fs::remove_file(&path).unwrap();
            write_new_document_with(&path, |file| file.write_all(b"mine")).unwrap();
            assert_eq!(fs::read(&path).unwrap(), b"mine");
            let left = fs::read_dir(directory.path()).unwrap().count();
            assert_eq!(left, 1, "no temporary file stays");
        }

        #[test]
        fn a_private_file_stays_private_while_it_is_saved() {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("secret.txt");
            fs::write(&path, b"old").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            let mode = |file: &fs::Metadata| file.permissions().mode() & 0o777;
            write_document_with(&path, |file| {
                assert_eq!(mode(&file.metadata()?), 0o600);
                file.write_all(b"new")
            })
            .unwrap();
            assert_eq!(mode(&fs::metadata(&path).unwrap()), 0o600);
        }

        #[test]
        fn atomic_save_preserves_executable_permissions() {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("script.sh");
            fs::write(&path, b"old").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o751)).unwrap();

            write_document_with(&path, |file| file.write_all(b"new")).unwrap();

            assert_eq!(fs::read(&path).unwrap(), b"new");
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o751
            );
        }

        #[test]
        fn atomic_save_preserves_user_extended_attributes_when_supported() {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("tagged.txt");
            fs::write(&path, b"old").unwrap();
            let name = OsStr::new("user.scratchpad-test");
            if rustix::fs::setxattr(&path, name, b"kept", XattrFlags::empty()).is_err() {
                return;
            }

            write_document_with(&path, |file| file.write_all(b"new")).unwrap();

            let file = File::open(&path).unwrap();
            assert_eq!(extended_attribute_value(&file, name).unwrap(), b"kept");
        }

        #[test]
        fn save_through_symlink_updates_target_without_replacing_link() {
            let directory = tempfile::tempdir().unwrap();
            let target = directory.path().join("target.txt");
            let link = directory.path().join("link.txt");
            fs::write(&target, b"old").unwrap();
            symlink(&target, &link).unwrap();

            write_document_with(&link, |file| file.write_all(b"new")).unwrap();

            assert!(
                fs::symlink_metadata(&link)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(fs::read(&target).unwrap(), b"new");
            assert_eq!(fs::read(&link).unwrap(), b"new");
        }

        #[test]
        fn hard_link_save_preserves_inode_and_all_linked_names() {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("document.txt");
            let alias = directory.path().join("alias.txt");
            fs::write(&path, b"old content").unwrap();
            fs::hard_link(&path, &alias).unwrap();
            let inode = fs::metadata(&path).unwrap().st_ino();

            write_document_with(&path, |file| file.write_all(b"new")).unwrap();

            assert_eq!(fs::metadata(&path).unwrap().st_ino(), inode);
            assert_eq!(fs::metadata(&alias).unwrap().st_ino(), inode);
            assert_eq!(fs::read(&path).unwrap(), b"new");
            assert_eq!(fs::read(&alias).unwrap(), b"new");
            assert!(recovery_artifacts(directory.path()).is_empty());
        }

        #[test]
        fn failed_in_place_save_retains_original_recovery_copy() {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("document.txt");
            let invalid_stage = directory.path().join("not-a-readable-file");
            fs::write(&path, b"recover me").unwrap();
            fs::create_dir(&invalid_stage).unwrap();

            let error = replace_in_place_with_recovery(&path, &invalid_stage).unwrap_err();

            let recoveries = recovery_artifacts(directory.path());
            assert_eq!(recoveries.len(), 1);
            assert_eq!(fs::read(&recoveries[0]).unwrap(), b"recover me");
            assert!(
                error
                    .to_string()
                    .contains(&recoveries[0].display().to_string())
            );
        }

        fn recovery_artifacts(directory: &Path) -> Vec<PathBuf> {
            fs::read_dir(directory)
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(OsStr::to_str)
                        .is_some_and(|name| name.contains(".scratchpad-recovery-"))
                })
                .collect()
        }
    }
}
