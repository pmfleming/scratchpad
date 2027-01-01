//! Safe Windows file identity comparison.
//!
//! It uses 128-bit file IDs, which ReFS needs, and the older 64-bit ones where
//! a filesystem has no others, as FAT and some network drives do.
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

/// Volume serial number and file ID. Those of one file are of one length, so
/// comparing it with itself never compares a short ID with a long one.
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
    long_identity(file).or_else(|error| match error.kind() {
        io::ErrorKind::Unsupported => short_identity(file),
        _ => Err(error),
    })
}

fn long_identity(file: &File) -> io::Result<FileId> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx,
    };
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
    checked(info.VolumeSerialNumber, info.FileId.Identifier)
}

fn short_identity(file: &File) -> io::Result<FileId> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    // https://learn.microsoft.com/windows/win32/api/fileapi/ns-fileapi-by_handle_file_information
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the borrowed File owns a live handle; info is writable and is
    // the structure this function fills.
    let success = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut info) };
    if success == 0 {
        return Err(or_unsupported(io::Error::last_os_error()));
    }
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if index == u64::MAX {
        return Err(no_identifier());
    }
    checked(
        info.dwVolumeSerialNumber.into(),
        u128::from(index).to_le_bytes(),
    )
}

/// An ID of only zeros or ones is how a filesystem says that it has none.
fn checked(volume: u64, id: [u8; 16]) -> io::Result<FileId> {
    if id == [0; 16] || id == [255; 16] {
        return Err(no_identifier());
    }
    Ok(FileId(volume, id))
}

fn no_identifier() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "filesystem did not provide a file identifier",
    )
}

/// The query itself is valid, so a filesystem that refuses its form has no such
/// identifiers.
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
