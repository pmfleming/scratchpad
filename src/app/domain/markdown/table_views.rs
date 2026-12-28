//! How the tables of a document are shown: wrapped to the pane or not (when
//! the user chose neither, as word wrap says), and the column widths the user
//! set. None of it is text: it is kept beside the document and saved with the
//! session, so it changes no byte, no revision and no undo step.
//!
//! Only tables the user changed are listed; a table is named by its header's
//! document line, which follows the document's edits ([`TableViews::follow`]).
//! A deleted table is remembered where it was, so undoing the deletion brings
//! it back as it was shown.
//!
//! A width is a share of the pane's, from one column's line to the next, so a
//! table keeps its place in the window when the view is zoomed or resized.
mod follow;
mod placing;
mod saved;

use super::FenceEdit;
pub(crate) use placing::{PlacedTables, Placing};
use saved::{Marks, SavedTable};
pub(crate) use saved::{ReadLine, SavedTables};
use std::sync::atomic::{AtomicU64, Ordering};

/// Edits of a document, and its line breaks after them.
pub(crate) type Followed = (Vec<FenceEdit>, usize);

/// Tables remembered; the one changed longest ago is forgotten first.
const MAX_TABLES: usize = 256;

/// Changes of a table's column count whose widths are kept.
const MAX_EARLIER: usize = 32;

/// How one table is shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TableView {
    /// The document line of its header row.
    first_line: usize,
    /// Whether its columns share the pane's width; `None`: as word wrap says.
    wrap: Option<bool>,
    /// The width set for each column, as a share of the pane's (`None`:
    /// automatic); empty when none is set.
    widths: Vec<Option<f32>>,
    /// The widths before each change of the column count, the last one last,
    /// for undoing them.
    earlier: Vec<Vec<Option<f32>>>,
    /// The table was deleted: how far below `first_line` its header was in
    /// the lines that went.
    lost: Option<usize>,
    /// What it is known by when the document is opened again, as of the last
    /// [`TableViews::save`].
    marks: Marks,
}

impl TableView {
    /// Whether the user has its columns share the pane's width, or not;
    /// `None`: they do with word wrap on.
    #[must_use]
    pub(crate) fn wrap(&self) -> Option<bool> {
        self.wrap
    }

    /// The width set for each of the table's `columns` columns, as a share of
    /// the pane's; empty when none is, or when they are of another number of
    /// columns.
    #[must_use]
    pub(crate) fn widths(&self, columns: usize) -> &[Option<f32>] {
        std::iter::once(&self.widths)
            .chain(self.earlier.iter().rev())
            .find(|widths| widths.len() == columns)
            .map_or(&[], Vec::as_slice)
    }

    fn is_default(&self) -> bool {
        let set = |widths: &[Option<f32>]| widths.iter().any(Option::is_some);
        self.wrap.is_none() && !set(&self.widths) && !self.earlier.iter().any(|widths| set(widths))
    }

    /// The widths for a table of `columns` columns, to change.
    fn widths_mut(&mut self, columns: usize) -> &mut Vec<Option<f32>> {
        if self.widths.len() != columns {
            let earlier = |widths: &Vec<_>| widths.len() == columns;
            match self.earlier.iter().rposition(earlier) {
                Some(at) => {
                    self.widths = self.earlier.swap_remove(at);
                    self.earlier.truncate(at);
                }
                None => self.replace_widths(vec![None; columns]),
            }
        }
        &mut self.widths
    }

    /// Sets the widths for another number of columns.
    fn replace_widths(&mut self, widths: Vec<Option<f32>>) {
        let before = std::mem::replace(&mut self.widths, widths);
        if self.earlier.len() >= MAX_EARLIER {
            self.earlier.remove(0);
        }
        if !before.is_empty() {
            self.earlier.push(before);
        }
    }

    fn is_at(&self, first_line: usize) -> bool {
        self.first_line == first_line && self.lost.is_none()
    }
}

/// The tables of one document that are not shown as they come.
#[derive(Clone, Debug, Default)]
pub(crate) struct TableViews {
    /// Most recently changed last.
    tables: Vec<TableView>,
    /// Names what `tables` says, for layouts made with it; 0 while empty.
    generation: u64,
    /// Line breaks of the document as last followed.
    newlines: usize,
    /// Saved tables that were not found in the document.
    absent: Vec<SavedTable>,
}

impl TableViews {
    /// None changed, for a document of `newlines` line breaks.
    #[must_use]
    pub(crate) fn at(newlines: usize) -> Self {
        Self {
            newlines,
            ..Self::default()
        }
    }

    #[must_use]
    pub(crate) fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    /// The tables as the session keeps them, `None` if there are none. Their
    /// marks are read again; one whose lines cannot be read keeps those it
    /// had.
    pub(crate) fn save(
        &mut self,
        waiting: Option<&SavedTables>,
        read: &mut ReadLine<'_>,
    ) -> Option<SavedTables> {
        for table in self.tables.iter_mut().filter(|table| table.lost.is_none()) {
            if let Some(marks) = Marks::read(read, table.first_line) {
                table.marks = marks;
            }
        }
        let waiting = waiting.map_or(&[][..], SavedTables::tables);
        let absent = self.absent.iter().chain(waiting).cloned();
        SavedTables::new(
            self.tables
                .iter()
                .map(SavedTable::of)
                .chain(absent)
                .collect(),
        )
    }

    /// Names the current choices: a layout made under another name is stale.
    #[must_use]
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether some table goes by the pane's width even without word wrap, so
    /// that layouts depend on it.
    #[must_use]
    pub(crate) fn any_by_pane(&self) -> bool {
        let mut shown = self.tables.iter().filter(|table| table.lost.is_none());
        shown.any(|table| table.wrap == Some(true) || !table.widths.is_empty())
    }

    /// How the table with its header on line `first_line` is shown; `None` as
    /// it comes.
    #[must_use]
    pub(crate) fn get(&self, first_line: usize) -> Option<&TableView> {
        self.tables.iter().rfind(|table| table.is_at(first_line))
    }

    /// Changes how the table at `first_line` is shown.
    fn change(&mut self, first_line: usize, change: impl FnOnce(&mut TableView)) {
        let index = self
            .tables
            .iter()
            .rposition(|table| table.is_at(first_line));
        let mut table = index.map_or_else(
            || TableView {
                first_line,
                ..TableView::default()
            },
            |index| self.tables.remove(index),
        );
        change(&mut table);
        self.put(first_line, Some(table));
    }

    /// Shows the table at `first_line` as `table` says (`None`: as it comes).
    pub(crate) fn put(&mut self, first_line: usize, table: Option<TableView>) {
        self.tables.retain(|other| !other.is_at(first_line));
        if let Some(table) = table.filter(|table| !table.is_default()) {
            if self.tables.len() >= MAX_TABLES {
                self.tables.remove(0);
            }
            self.tables.push(TableView {
                first_line,
                ..table
            });
        }
        self.renew();
    }

    fn renew(&mut self) {
        // Never reused, so no layout of an earlier state is taken for a
        // current one.
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.generation = if self.tables.is_empty() {
            0
        } else {
            NEXT.fetch_add(1, Ordering::Relaxed)
        };
    }

    pub(crate) fn set_wrap(&mut self, first_line: usize, wrap: bool) {
        self.change(first_line, |table| table.wrap = Some(wrap));
    }

    /// Sets the widths of some of the `columns` columns of the table at
    /// `first_line`, as shares of the pane's (`None`: automatic).
    pub(crate) fn set_widths(
        &mut self,
        first_line: usize,
        columns: usize,
        widths: impl IntoIterator<Item = (usize, Option<f32>)>,
    ) {
        self.change(first_line, |table| {
            let all = table.widths_mut(columns);
            for (column, width) in widths {
                if let Some(slot) = all.get_mut(column) {
                    *slot = width;
                }
            }
        });
    }

    /// Makes every column of the table at `first_line` automatic.
    pub(crate) fn reset_widths(&mut self, first_line: usize) {
        self.change(first_line, |table| {
            table.widths.clear();
            table.earlier.clear();
        });
    }

    /// The table at `first_line`, which had `columns` columns, got a new
    /// column `at` (`inserted`) or lost it: the other columns keep theirs.
    pub(crate) fn column_changed(
        &mut self,
        first_line: usize,
        columns: usize,
        at: usize,
        inserted: bool,
    ) {
        let is_set = |table: &TableView| !table.widths.is_empty() || !table.earlier.is_empty();
        if !self.get(first_line).is_some_and(is_set) {
            return;
        }
        self.change(first_line, |table| {
            let mut widths = table.widths_mut(columns).clone();
            if inserted {
                widths.insert(at.min(widths.len()), None);
            } else if at < widths.len() {
                widths.remove(at);
            }
            table.replace_widths(widths);
        });
    }
}
