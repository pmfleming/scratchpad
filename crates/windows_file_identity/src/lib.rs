//! Safe Windows file identity comparison using full 128-bit file IDs.
#![cfg(windows)]

use std::{fs::File, io, path::Path};

#[cfg(test)]
mod tests;

/// Compares physical identity while both file handles remain open.
///
/// Returns an error if either path cannot be opened, of the kind `Unsupported`
/// if its filesystem does not provide a supported file identifier.
pub fn same_file(left: &Path, right: &Path) -> io::Result<bool> {
    let left = open(left)?;
    let right = open(right)?;
    Ok(identity(&left)? == identity(&right)?)
}

fn open(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    std::fs::OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

/// Volume serial number and 128-bit file ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileId(u64, [u8; 16]);

/// Reads the identifier of the file at the end of `path`.
///
/// The file can be replaced as soon as this returns, so equal identifiers are
/// a hint for [`same_file`] to confirm. Returns an error like `same_file`.
pub fn file_id(path: &Path) -> io::Result<FileId> {
    identity(&open(path)?)
}

fn identity(file: &File) -> io::Result<FileId> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx,
    };
    // Full 128-bit IDs support ReFS; unsupported filesystems yield uncertainty.
    // https://learn.microsoft.com/windows/win32/api/winbase/ns-winbase-file_id_info
    let mut info = FILE_ID_INFO::default();
    // SAFETY: the borrowed File owns a live handle; info is writable,
    // correctly aligned, and exactly the size required by FileIdInfo.
    let success = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&raw mut info).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if success == 0 {
        return Err(or_unsupported(io::Error::last_os_error()));
    }
    if info.FileId.Identifier == [0; 16] || info.FileId.Identifier == [255; 16] {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "filesystem did not provide a file identifier",
        ));
    }
    Ok(FileId(info.VolumeSerialNumber, info.FileId.Identifier))
}

/// The query itself is valid, so a filesystem that refuses its form (FAT and
/// some network drives do) has no such identifiers.
fn or_unsupported(error: io::Error) -> io::Error {
    use windows_sys::Win32::Foundation::{
        ERROR_INVALID_FUNCTION, ERROR_INVALID_LEVEL, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED,
    };
    const REFUSALS: [u32; 4] = [
        ERROR_INVALID_FUNCTION,
        ERROR_INVALID_LEVEL,
        ERROR_INVALID_PARAMETER,
        ERROR_NOT_SUPPORTED,
    ];
    match error.raw_os_error() {
        Some(code) if REFUSALS.contains(&code.cast_unsigned()) => {
            io::Error::new(io::ErrorKind::Unsupported, error)
        }
        _ => error,
    }
}
