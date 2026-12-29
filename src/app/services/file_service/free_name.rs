//! Giving a file a name that no other file has.
use std::io;
use std::path::Path;

/// Renames `from` to `to`. A file that has that name already is kept, and the
/// error is `AlreadyExists`.
pub(super) fn rename_to_free_name(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(()),
            Err(rustix::io::Errno::EXIST) => return Err(io::ErrorKind::AlreadyExists.into()),
            // Not every file system can do that.
            Err(_) => {}
        }
    }
    claim_and_rename(from, to)
}

/// Takes the name with an empty file first, which the rename then replaces.
fn claim_and_rename(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::symlink_metadata(from)?;
    std::fs::File::create_new(to)?;
    std::fs::rename(from, to).inspect_err(|_| {
        let _ = std::fs::remove_file(to);
    })
}

/// Whether `to` is another spelling of the name of the file `from`, on a file
/// system that takes capital and small letters for the same.
pub(super) fn is_recased(from: &Path, to: &Path) -> bool {
    let lower = |path: &Path| path.as_os_str().to_string_lossy().to_lowercase();
    lower(from) == lower(to)
        && crate::app::platform::file_identity::same_file(from, to).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::{claim_and_rename, rename_to_free_name};
    use std::io::ErrorKind;

    #[test]
    fn a_name_that_is_taken_keeps_its_file() {
        for rename in [rename_to_free_name, claim_and_rename] {
            let root = tempfile::tempdir().unwrap();
            let path = |name: &str| root.path().join(name);
            let read = |name: &str| std::fs::read_to_string(path(name)).ok();
            std::fs::write(path("mine"), "mine").unwrap();
            std::fs::write(path("theirs"), "theirs").unwrap();

            let taken = rename(&path("mine"), &path("theirs")).unwrap_err();
            assert_eq!(taken.kind(), ErrorKind::AlreadyExists);
            assert_eq!(read("mine").as_deref(), Some("mine"));
            assert_eq!(read("theirs").as_deref(), Some("theirs"));

            rename(&path("mine"), &path("free")).unwrap();
            assert_eq!(read("mine"), None);
            assert_eq!(read("free").as_deref(), Some("mine"));

            let gone = rename(&path("mine"), &path("other")).unwrap_err();
            assert_eq!(gone.kind(), ErrorKind::NotFound);
            assert_eq!(read("other"), None);
        }
    }
}
