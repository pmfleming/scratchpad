//! Keeping the shown tables at their headers while the document is edited.
//!
//! An edit names the lines it replaced and what the new ones are. A header
//! among them is still there when a delimiter row follows the line it should
//! be on now; when none does, the table was deleted, and is kept, lost, with
//! its place in what was deleted: an undo puts the same lines back.
use super::super::fence_edit::{FenceEdit, NextLine};
use super::{TableView, TableViews};
use crate::app::domain::markdown::LineClass;
use std::ops::Range;

impl TableViews {
    /// Follows the edits `edits`, which left the document with `newlines`
    /// line breaks: every table stays at its header's line.
    pub(crate) fn follow(&mut self, edits: &[FenceEdit], newlines: usize) {
        let before = std::mem::replace(&mut self.newlines, newlines);
        if self.tables.is_empty() {
            return;
        }
        // What the edits that were not read line by line did to the count.
        let known: isize = edits.iter().map(lines_added).sum();
        let mut unread = newlines as isize - before as isize - known;
        for edit in edits {
            match edit {
                FenceEdit::Lines {
                    first_line,
                    removed_breaks,
                    new_lines,
                    next_line,
                    ..
                } => {
                    let lines = EditedLines {
                        old: *first_line..first_line + removed_breaks + 1,
                        new: new_lines,
                        next: next_line.as_ref(),
                    };
                    lines.move_tables(&mut self.tables);
                }
                FenceEdit::Rescan { first_line } => {
                    for table in &mut self.tables {
                        move_unread(table, *first_line, unread);
                    }
                    unread = 0;
                }
            }
        }
    }
}

/// Lines `edit` added, as far as it says.
fn lines_added(edit: &FenceEdit) -> isize {
    match edit {
        FenceEdit::Lines {
            removed_breaks,
            new_lines,
            ..
        } => new_lines.len() as isize - 1 - *removed_breaks as isize,
        FenceEdit::Rescan { .. } => 0,
    }
}

/// Moves `table` with an edit of which only its first line and the lines it
/// `added` are known.
fn move_unread(table: &mut TableView, first_line: usize, added: isize) {
    let Some(within) = table.first_line.checked_sub(first_line) else {
        return;
    };
    let count = added.unsigned_abs();
    let found = table.lost.filter(|lost| within == 0 && *lost <= count);
    if added > 0 && found.is_some() {
        table.first_line += found.unwrap_or_default();
        table.lost = None;
    } else if within == 0 {
        // Above the lines added or removed.
    } else if added < 0 && within <= count {
        table.first_line = first_line;
        if within < count {
            table.lost = Some(within);
        }
    } else {
        table.first_line = table.first_line.saturating_add_signed(added);
    }
}

/// Lines of the document replaced by others.
struct EditedLines<'a> {
    /// The lines that were replaced.
    old: Range<usize>,
    new: &'a [LineClass],
    /// The line after them.
    next: Option<&'a NextLine>,
}

impl EditedLines<'_> {
    fn move_tables(&self, tables: &mut [TableView]) {
        let mut within = Vec::new();
        for (index, table) in tables.iter_mut().enumerate() {
            if table.first_line >= self.old.end {
                table.first_line = table.first_line - self.old.len() + self.new.len();
            } else if table.first_line >= self.old.start {
                within.push(index);
            }
        }
        if !within.is_empty() {
            self.find_headers(tables, within);
        }
    }

    /// Finds where the headers of the tables at `within` are now: as far from
    /// the edited lines' end as before, or from their start, or at the first
    /// header left. No two get the same one.
    fn find_headers(&self, tables: &mut [TableView], mut within: Vec<usize>) {
        let mut taken: Vec<usize> = Vec::new();
        for place in [
            Self::as_far_from_end,
            Self::as_far_from_start,
            Self::anywhere,
        ] {
            within.retain(|&index| {
                let table = &mut tables[index];
                let Some(at) = place(self, table, &taken) else {
                    return true;
                };
                taken.push(at);
                table.first_line = self.old.start + at;
                table.lost = None;
                false
            });
        }
        for index in within {
            let table = &mut tables[index];
            let offset = table.first_line - self.old.start;
            table.lost = table.lost.or(Some(offset));
            table.first_line = self.old.start;
        }
    }

    fn as_far_from_end(&self, table: &TableView, taken: &[usize]) -> Option<usize> {
        let after = self.old.end - table.first_line;
        let at = self.new.len().checked_sub(after)?;
        (table.lost.is_none() && self.may_be_header(at) && !taken.contains(&at)).then_some(at)
    }

    fn as_far_from_start(&self, table: &TableView, taken: &[usize]) -> Option<usize> {
        let at = match table.lost {
            Some(lost) if table.first_line == self.old.start => lost,
            Some(_) => return None,
            None => table.first_line - self.old.start,
        };
        (self.is_header(at) && !taken.contains(&at)).then_some(at)
    }

    fn anywhere(&self, table: &TableView, taken: &[usize]) -> Option<usize> {
        if table.lost.is_some() {
            return None;
        }
        (0..self.new.len()).find(|at| self.is_header(*at) && !taken.contains(at))
    }

    /// Whether a delimiter row follows new line `at`; `None` if that is not
    /// known.
    fn header(&self, at: usize) -> Option<bool> {
        let below = self.new.get(at + 1).or(match self.next {
            Some(NextLine::Whole(class) | NextLine::Start(class)) => Some(class),
            None => None,
        })?;
        Some(at < self.new.len() && below.delimiter_row())
    }

    fn is_header(&self, at: usize) -> bool {
        self.header(at) == Some(true)
    }

    fn may_be_header(&self, at: usize) -> bool {
        self.header(at) != Some(false)
    }
}
