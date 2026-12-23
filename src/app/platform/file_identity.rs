//! Physical identity is compared while both handles are alive, never cached.
//! An identifier read on its own only says which files are worth comparing.
#[cfg(windows)]
pub(crate) use windows_file_identity::{FileId, file_id, same_file};

#[cfg(unix)]
use std::{fs::File, fs::Metadata, io, path::Path};

/// Device and inode number.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FileId(u64, u64);

#[cfg(unix)]
pub(crate) fn same_file(left: &Path, right: &Path) -> io::Result<bool> {
    // An inode number is free for another file once nothing holds the first,
    // so both files stay open until the comparison is made.
    let files = [open(left)?, open(right)?];
    Ok(identity(&files[0].metadata()?)? == identity(&files[1].metadata()?)?)
}

/// The identifier of the file at the end of `path` now. The file can be
/// replaced and the number reused as soon as this returns: a hint for
/// `same_file` to confirm.
#[cfg(unix)]
pub(crate) fn file_id(path: &Path) -> io::Result<FileId> {
    identity(&std::fs::metadata(path)?)
}

#[cfg(unix)]
fn open(path: &Path) -> io::Result<File> {
    // Linux O_PATH observes identity without opening a FIFO/device for data I/O.
    #[cfg(target_os = "linux")]
    {
        let fd = rustix::fs::open(
            path,
            rustix::fs::OFlags::PATH | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )?;
        Ok(File::from(fd))
    }
    #[cfg(not(target_os = "linux"))]
    {
        File::open(path)
    }
}

#[cfg(unix)]
fn identity(file: &Metadata) -> io::Result<FileId> {
    use std::os::unix::fs::MetadataExt;
    if file.ino() == 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "filesystem did not provide an inode",
        ));
    }
    Ok(FileId(file.dev(), file.ino()))
}
