//! The disk file's text for a comparison with a tab: the disk change
//! dialog's first hunk and the lines the editor marks as changed.
use super::FileService;
use crate::app::domain::TextDocument;
use std::io;
use std::path::Path;

/// Disk files above this are not compared.
pub(crate) const COMPARE_LIMIT: u64 = 32 * 1024 * 1024;

impl FileService {
    /// The text of the file at `path`, decoded as `encoding`, unless it is
    /// larger than [`COMPARE_LIMIT`].
    pub(crate) fn read_for_comparison(path: &Path, encoding: &str) -> io::Result<TextDocument> {
        if std::fs::metadata(path)?.len() > COMPARE_LIMIT {
            return Err(io::Error::other("Too large to compare"));
        }
        Ok(Self::read_file_with_encoding(path, encoding)?.document)
    }
}
