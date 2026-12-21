//! Which lines of a document differ from a baseline, on the analysis lane.
use crate::app::domain::DocumentSnapshot;
use crate::app::domain::buffer::{LineRun, line_diff};
use crate::app::services::background_io::LineBaseline;
use crate::app::services::file_service::{COMPARE_LIMIT, FileService};
use std::io;

/// The runs of lines of `snapshot` that differ from `baseline`, and the
/// digest of the disk text when the baseline is the disk file. Texts above
/// [`COMPARE_LIMIT`] are not compared.
pub(super) fn compare_lines(
    snapshot: &DocumentSnapshot,
    baseline: &LineBaseline,
) -> io::Result<(Option<String>, Vec<LineRun>)> {
    if snapshot.len_bytes() as u64 > COMPARE_LIMIT {
        return Err(io::Error::other("Too large to compare"));
    }
    let (digest, old) = match baseline {
        LineBaseline::Disk { path, encoding } => {
            let disk = FileService::read_for_comparison(path, encoding)?;
            (Some(disk.try_content_digest()?), disk.try_extract_text()?)
        }
        LineBaseline::Reloaded(before) if before.len_bytes() as u64 <= COMPARE_LIMIT => {
            (None, before.try_search_text(None)?.0.to_string())
        }
        LineBaseline::Reloaded(_) => return Err(io::Error::other("Too large to compare")),
    };
    let (new, _) = snapshot.try_search_text(None)?;
    Ok((digest, line_diff::changed_lines(&old, &new)))
}
