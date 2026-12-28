//! A document's Markdown state: its fence index, its table locator and how
//! its tables are shown, kept in step with the document's edit log.
use super::FenceIndex;
use super::fence_scan::FenceScanJob;
use super::table_locator::{AwaitedText, MAX_ROW_BYTES, line_text};
use super::table_locator::{GridTable, SliceLines, TableLocator};
use super::table_make::{Makeable, PointedLines};
use super::table_views::TableViews;
use super::table_views::{Followed, PlacedTables, SavedTables};
use crate::app::domain::TextDocument;
use crate::app::domain::buffer::{FenceEditsTaken, FenceLogWatch, PieceTreeLite, SnapshotRevision};
use std::sync::Arc;

/// The fence index and table locator of one document with Markdown on, and
/// how far into the document's edit log they have caught up. See
/// `TextDocument::take_fence_edits`.
pub(crate) struct DocumentFences {
    index: FenceIndex,
    tables: TableLocator,
    makeable: Makeable,
    views: TableViews,
    /// [`TableViews::generation`] when the session was last told of a change.
    known_views: u64,
    /// Saved tables not yet found in the document.
    waiting: Option<Waiting>,
    /// What [`Self::save_tables`] last saved: the views and the text.
    saved: Option<(u64, SnapshotRevision)>,
    log_token: u64,
    /// Where the document's log reports its edits, if anyone watches.
    watch: Option<FenceLogWatch>,
}

/// Saved tables that a scan looks for (see `FenceScanJob::place_tables`).
struct Waiting {
    tables: SavedTables,
    /// The edits made since that scan began.
    edits: Vec<Followed>,
}

/// What [`DocumentFences::catch_up`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FenceCatchUp {
    /// The document had not changed.
    Current,
    /// The logged edits were applied.
    Edited,
    /// The document could not be related to the index (a replaced document,
    /// or a change that skipped the log): the index starts again from line 0.
    Reset,
}

impl DocumentFences {
    /// An empty index for `document`, which from now on logs its edits.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn start(document: &mut TextDocument) -> Self {
        Self::start_watched(document, None)
    }

    /// [`Self::start`], the document's log reporting to `watch`.
    #[must_use]
    pub(crate) fn start_watched(document: &mut TextDocument, watch: Option<FenceLogWatch>) -> Self {
        Self {
            index: FenceIndex::new(),
            tables: TableLocator::new(),
            makeable: Makeable::default(),
            views: TableViews::at(newlines(document)),
            known_views: 0,
            waiting: None,
            saved: None,
            log_token: document.start_fence_edit_log_watched(watch.as_ref()),
            watch,
        }
    }

    #[must_use]
    pub(crate) fn index(&self) -> &FenceIndex {
        &self.index
    }

    pub(crate) fn index_mut(&mut self) -> &mut FenceIndex {
        &mut self.index
    }

    #[must_use]
    pub(crate) fn tables(&self) -> &TableLocator {
        &self.tables
    }

    /// How the document's tables are shown, as of the last
    /// [`Self::catch_up`].
    #[must_use]
    pub(crate) fn views(&self) -> &TableViews {
        &self.views
    }

    pub(crate) fn views_mut(&mut self) -> &mut TableViews {
        &mut self.views
    }

    /// Whether how the tables are shown has changed since the last call: a
    /// change the session keeps.
    pub(crate) fn take_views_changed(&mut self) -> bool {
        let now = self.views.generation();
        std::mem::replace(&mut self.known_views, now) != now
    }

    /// The document's tables are to be shown as `saved`, once the next scan
    /// has found them.
    pub(crate) fn show_saved(&mut self, saved: SavedTables) {
        self.waiting = Some(Waiting {
            tables: saved,
            edits: Vec::new(),
        });
    }

    /// Brings `tables`, what the last call left, up to date: the document's
    /// tables as the session keeps them. Waits for no text: a table whose lines are not
    /// in memory is known by what they were.
    pub(crate) fn save_tables(
        &mut self,
        document: &mut TextDocument,
        tables: &mut Option<SavedTables>,
    ) {
        self.catch_up(document);
        let state = (self.views.generation(), document.snapshot_revision());
        if self.saved.as_ref() == Some(&state) {
            return;
        }
        self.saved = Some(state);
        let tree = document.piece_tree();
        let newlines = tree.metrics().newlines;
        let mut read = |line: usize| {
            let mut awaited = AwaitedText::default();
            let line = Some(line).filter(|line| *line <= newlines)?;
            line_text(tree, line, MAX_ROW_BYTES, Some(&mut awaited))
        };
        let waiting = self.waiting.as_ref().map(|waiting| &waiting.tables);
        *tables = self.views.save(waiting, &mut read);
    }

    /// Prepares a scan of `document`, which this has caught up with: see
    /// [`FenceIndex::begin_scan`].
    #[must_use = "the job must be queued, or the scan abandoned"]
    pub(crate) fn begin_scan(&mut self, job_id: u64, document: &TextDocument) -> Box<FenceScanJob> {
        let mut job = self.index.begin_scan(job_id, document.snapshot());
        if let Some(waiting) = &mut self.waiting {
            waiting.edits.clear();
            job.place_tables(waiting.tables.clone());
        }
        job
    }

    /// Shows the tables a batch of the scan in progress found.
    pub(crate) fn place_tables(&mut self, placed: PlacedTables) {
        if let Some(waiting) = self.waiting.take() {
            let known = !self.take_views_changed();
            self.views.place(placed, &waiting.edits);
            if known {
                // As the session has it.
                self.known_views = self.views.generation();
            }
        }
    }

    /// Forgets every table the locator found (first-display measurement).
    pub(crate) fn forget_tables(&mut self) {
        self.tables.clear();
    }

    /// The grid tables with a line in `slice`, for the document as of the
    /// last [`Self::catch_up`]. See [`TableLocator::grid_tables`].
    pub(crate) fn grid_tables(
        &mut self,
        tree: &PieceTreeLite,
        slice: SliceLines<'_>,
    ) -> Vec<Arc<GridTable>> {
        self.tables.grid_tables(tree, &self.index, slice)
    }

    /// The grid table holding document line `line`, for the document as of
    /// the last [`Self::catch_up`]. See [`TableLocator::table_at_line`].
    pub(crate) fn table_at_line(
        &mut self,
        tree: &PieceTreeLite,
        line: usize,
    ) -> Option<Arc<GridTable>> {
        self.tables.table_at_line(tree, &self.index, line)
    }

    /// Whether the lines `pointed` can be made a table, for the document as
    /// of the last [`Self::catch_up`], of revision `revision`; `None` when
    /// they hold no pipe.
    pub(crate) fn can_make_table(
        &mut self,
        tree: &PieceTreeLite,
        revision: u64,
        pointed: PointedLines,
    ) -> Option<bool> {
        self.makeable.get((tree, revision), &self.index, pointed)
    }

    /// Applies the edits `document` logged since the last call, so the index
    /// and the table locator describe the document as it is now. O(1) when
    /// the document has not changed.
    pub(crate) fn catch_up(&mut self, document: &mut TextDocument) -> FenceCatchUp {
        let (taken, token) = document.take_fence_edits(self.log_token, self.watch.as_ref());
        self.log_token = token;
        let outcome = match &taken {
            FenceEditsTaken::Current => return FenceCatchUp::Current,
            FenceEditsTaken::Edits(_) => FenceCatchUp::Edited,
            FenceEditsTaken::Reset => FenceCatchUp::Reset,
        };
        let edits = taken.into_edits();
        let newlines = newlines(document);
        if outcome == FenceCatchUp::Reset {
            // Nothing says where a table went: the scan that starts again
            // looks for them.
            let waiting = self.waiting.take().map(|waiting| waiting.tables);
            let saved = self.views.save(waiting.as_ref(), &mut |_| None);
            self.views = TableViews::at(newlines);
            if let Some(saved) = saved {
                self.show_saved(saved);
            }
        } else {
            self.views.follow(&edits, newlines);
            if let Some(waiting) = &mut self.waiting {
                waiting.edits.push((edits.clone(), newlines));
            }
        }
        for edit in &edits {
            self.index.apply_edit(edit);
            self.tables.apply_edit(edit);
        }
        outcome
    }
}

fn newlines(document: &TextDocument) -> usize {
    document.piece_tree().metrics().newlines
}
