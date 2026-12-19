//! The search worker's file-name step, for `benches/search_speed.rs`.
use crate::app::services::search::{SearchProgram, first_match};

/// Matches `program` against each name as a search with file names
/// included does once per target; returns how many names matched.
pub fn count_file_name_hits(names: &[String], program: &SearchProgram) -> usize {
    names
        .iter()
        .filter(|name| first_match(name, program).is_some())
        .count()
}
