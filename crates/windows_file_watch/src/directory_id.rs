//! Which directory is at a path, to notice that another one took its place.
use std::{io, path::Path};

#[cfg(windows)]
use windows_file_identity::{FileId, file_id};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DirectoryId(FileId);

impl DirectoryId {
    /// The directory at `path`, if that can be told.
    pub(crate) fn of(path: &Path) -> Option<Self> {
        file_id(path).ok().map(Self)
    }

    /// False if another directory is at `path` now, or none. A look that
    /// failed otherwise says nothing.
    pub(crate) fn may_be_at(self, path: &Path) -> bool {
        match file_id(path) {
            Ok(id) => id == self.0,
            Err(error) => error.kind() != io::ErrorKind::NotFound,
        }
    }
}

/// For the tests, which also run where the crate is not used.
#[cfg(unix)]
type FileId = (u64, u64);

#[cfg(unix)]
fn file_id(path: &Path) -> io::Result<FileId> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).map(|directory| (directory.dev(), directory.ino()))
}
