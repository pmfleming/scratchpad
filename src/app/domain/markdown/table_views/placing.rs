//! Finding the tables of a saved document again in the text it has now.
//!
//! Runs on the analysis lane, before a fence scan (see `fence_scan`), so the
//! tables are shown as saved from the first frame they are drawn as grids. A
//! file that did not change has each table where it was: a few lines are
//! read. Otherwise the whole text is searched, a bounded step at a time, for
//! the headers of tables, and each saved table goes to the one most like it:
//! by the names of the columns, then the lines around it, then the distance.
//! A width stays with its column's name, wherever the column is now. A table
//! nothing is like is not guessed at: what was saved of it is kept, in case
//! the file changes back.
use super::super::fence_scan::FenceScanJob;
use super::super::table_locator::MAX_ROW_BYTES;
use super::saved::{Marks, SavedTable, SavedTables};
use super::{MAX_TABLES, TableView, TableViews};
use crate::app::domain::DocumentSnapshot;
use crate::app::domain::buffer::PieceTreeLite;

/// Headers looked at in a text searched for tables.
const MAX_HEADERS: usize = 4096;
/// Of those, how many one step reads.
const HEADERS_PER_STEP: usize = 256;

/// The saved tables of a text.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PlacedTables {
    tables: Vec<TableView>,
    /// Those that are not in it.
    absent: Vec<SavedTable>,
    /// Line breaks of the text.
    newlines: usize,
}

/// Looks for the tables `saved` in a document.
pub(crate) struct Placing {
    saved: SavedTables,
    stage: Stage,
}

enum Stage {
    /// They may be where they were.
    InPlace,
    /// The text is read for the lines of headers.
    Search(Box<FenceScanJob>),
    /// The headers are read.
    Read {
        /// Lines still to read.
        lines: std::vec::IntoIter<usize>,
        found: Vec<(usize, Marks)>,
    },
}

impl Placing {
    #[must_use]
    pub(crate) fn new(saved: SavedTables) -> Self {
        Self {
            saved,
            stage: Stage::InPlace,
        }
    }

    /// One bounded step over `snapshot`, reading about `step_bytes` bytes;
    /// the tables once they are found.
    pub(crate) fn step(
        &mut self,
        snapshot: &DocumentSnapshot,
        step_bytes: usize,
    ) -> Option<PlacedTables> {
        let tree = snapshot.piece_tree();
        let mut read = |line| read_line(tree, line);
        let found = match &mut self.stage {
            Stage::InPlace => {
                let marks = |table: &SavedTable| {
                    let marks = Marks::read(&mut read, table.line)?;
                    (marks == table.marks).then_some((table.line, marks))
                };
                let found = self.saved.tables().iter().map(marks).collect();
                let Some(found) = found else {
                    self.stage = Stage::Search(FenceScanJob::for_headers(snapshot.clone()));
                    return None;
                };
                found
            }
            Stage::Search(job) => {
                if job.step(step_bytes).finished {
                    let mut lines = job.take_headers();
                    lines.truncate(MAX_HEADERS);
                    self.stage = Stage::Read {
                        found: Vec::with_capacity(lines.len()),
                        lines: lines.into_iter(),
                    };
                }
                return None;
            }
            Stage::Read { lines, found } => {
                for line in lines.by_ref().take(HEADERS_PER_STEP) {
                    found.extend(Marks::read(&mut read, line).map(|marks| (line, marks)));
                }
                if lines.len() > 0 {
                    return None;
                }
                std::mem::take(found)
            }
        };
        let (tables, absent) = matched(self.saved.tables(), &found);
        Some(PlacedTables {
            tables,
            absent,
            newlines: tree.metrics().newlines,
        })
    }
}

/// The text of `line`, waiting for the disk if need be.
fn read_line(tree: &PieceTreeLite, line: usize) -> Option<String> {
    if line > tree.metrics().newlines {
        return None;
    }
    super::super::table_locator::line_text(tree, line, MAX_ROW_BYTES, None)
}

/// Gives each of `saved` the header among `found` that is most like it, no
/// two the same; and those that none is like.
fn matched(saved: &[SavedTable], found: &[(usize, Marks)]) -> (Vec<TableView>, Vec<SavedTable>) {
    let found_names: Vec<Vec<u32>> = found
        .iter()
        .map(|(_, marks)| sorted(&marks.names))
        .collect();
    let mut pairs: Vec<(u32, usize, usize, usize)> = Vec::new();
    for (index, table) in saved.iter().enumerate() {
        let names = sorted(&table.marks.names);
        let found = found.iter().zip(&found_names).enumerate();
        pairs.extend(found.filter_map(|(at, ((line, marks), found_names))| {
            let likeness = likeness(table, *line, marks, (&names, found_names))?;
            Some((likeness, line.abs_diff(table.line), index, at))
        }));
    }
    pairs.sort_unstable_by_key(|&(likeness, distance, index, at)| {
        (std::cmp::Reverse(likeness), distance, index, at)
    });
    let mut place: Vec<Option<usize>> = vec![None; saved.len()];
    let mut taken = vec![false; found.len()];
    for (_, _, index, at) in pairs {
        if place[index].is_none() && !taken[at] {
            place[index] = Some(at);
            taken[at] = true;
        }
    }
    let mut tables = Vec::new();
    let mut absent = Vec::new();
    for (table, at) in saved.iter().zip(place) {
        match at.and_then(|at| found.get(at)) {
            Some((line, marks)) => tables.push(TableView {
                first_line: *line,
                wrap: table.wrap,
                widths: widths_by_name(table, marks),
                marks: marks.clone(),
                ..TableView::default()
            }),
            None => absent.push(table.clone()),
        }
    }
    (tables, absent)
}

fn sorted(names: &[u32]) -> Vec<u32> {
    let mut names = names.to_vec();
    names.sort_unstable();
    names
}

/// How much like the saved `table` the table on `line` with `marks` is, the
/// names of the columns of each sorted; `None` if it is another. The names
/// count for up to 400, a line around it for 100: under the same heading and with
/// the same first row a table with one column of three renamed is likelier
/// the same than one with all the names somewhere else.
fn likeness(
    table: &SavedTable,
    line: usize,
    marks: &Marks,
    (names, found): (&[u32], &[u32]),
) -> Option<u32> {
    if names.is_empty() {
        // Saved before its text could be read: only its place says which.
        let columns = [0, found.len()];
        return (line == table.line && columns.contains(&table.widths.len())).then_some(1);
    }
    let around = table.marks.same_around(marks);
    let both = names.len() + found.len();
    let same = 2 * common(names, found);
    let renamed = around == 2 && names.len() == found.len();
    (2 * same >= both || renamed).then(|| (400 * same / both + 100 * around) as u32)
}

/// How many of the names `a` and `b`, each in order, are in both.
fn common(a: &[u32], b: &[u32]) -> usize {
    let mut b = b.iter().peekable();
    a.iter()
        .filter(|name| {
            while b.next_if(|other| other < name).is_some() {}
            b.next_if_eq(name).is_some()
        })
        .count()
}

/// The widths of `table` for the columns `marks` names: each goes with its
/// column's name, or, in a table of as many columns, a renamed one's with its
/// place.
fn widths_by_name(table: &SavedTable, marks: &Marks) -> Vec<Option<f32>> {
    let (old, new) = (&table.marks.names, &marks.names);
    if old == new || table.widths.len() != old.len() {
        return table.widths.clone();
    }
    let mut left: Vec<Option<u32>> = old.iter().copied().map(Some).collect();
    let mut widths = vec![None; new.len()];
    let mut renamed = Vec::new();
    for (column, name) in new.iter().enumerate() {
        match left.iter().position(|other| *other == Some(*name)) {
            Some(at) => {
                left[at] = None;
                widths[column] = table.widths[at];
            }
            None => renamed.push(column),
        }
    }
    if old.len() == new.len() {
        for column in renamed {
            if left[column].is_some() {
                widths[column] = table.widths[column];
            }
        }
    }
    widths
}

impl TableViews {
    /// Shows the tables `placed`, found in the text as it was before `edits`
    /// (each with the line breaks it left), as they were saved; the user's
    /// choices since then stay.
    pub(crate) fn place(&mut self, placed: PlacedTables, edits: &[super::Followed]) {
        let mut found = Self::at(placed.newlines);
        found.tables = placed.tables;
        for (edits, newlines) in edits {
            found.follow(edits, *newlines);
        }
        let chosen = |line| self.tables.iter().any(|table| table.is_at(line));
        let mut tables: Vec<TableView> = (found.tables.into_iter())
            .filter(|table| table.lost.is_some() || !chosen(table.first_line))
            .filter(|table| !table.is_default())
            .collect();
        tables.append(&mut self.tables);
        let extra = tables.len().saturating_sub(MAX_TABLES);
        self.tables = tables.split_off(extra);
        self.absent = placed.absent;
        self.renew();
    }
}

#[cfg(test)]
mod tests;
