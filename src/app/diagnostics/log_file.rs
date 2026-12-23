//! The log on disk: one JSON record a line, and never much over `LARGEST`.
use super::model::AppDiagnostic;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// A log longer than this is shortened before the next record is added.
pub(super) const LARGEST: u64 = 4 * 1024 * 1024;
/// How much of its end a log keeps then.
pub(super) const KEPT: u64 = 1024 * 1024;

pub(super) fn append(path: &Path, diagnostic: &AppDiagnostic) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    let length = file.metadata()?.len();
    if length > LARGEST {
        // Not through `file`: Windows lets a file open for appending only grow.
        fs::write(path, whole_records_at_the_end(path, length)?)?;
    }
    let mut line = serde_json::to_string(diagnostic).map_err(io::Error::other)?;
    line.push('\n');
    file.write_all(line.as_bytes())
}

/// The records in the last `KEPT` bytes, without the one that is cut.
fn whole_records_at_the_end(path: &Path, length: u64) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(length.saturating_sub(KEPT)))?;
    let mut end = Vec::new();
    file.take(KEPT).read_to_end(&mut end)?;
    let cut = end.iter().position(|byte| *byte == b'\n');
    end.drain(..cut.map_or(end.len(), |newline| newline + 1));
    Ok(end)
}
