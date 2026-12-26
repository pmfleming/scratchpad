//! A document's Markdown state: its fence index and table locator, kept in
//! step with the document's edit log.
use super::FenceIndex;
use super::table_locator::{GridTable, SliceLines, TableLocator};
use super::table_make::{Makeable, PointedLines};
use crate::app::domain::TextDocument;
use crate::app::domain::buffer::{FenceEditsTaken, FenceLogWatch, PieceTreeLite};
use std::sync::Arc;

/// The fence index and table locator of one document with Markdown on, and
/// how far into the document's edit log they have caught up. See
/// `TextDocument::take_fence_edits`.
pub(crate) struct DocumentFences {
    index: FenceIndex,
    tables: TableLocator,
    makeable: Makeable,
    log_token: u64,
    /// Where the document's log reports its edits, if anyone watches.
    watch: Option<FenceLogWatch>,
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
        for edit in &taken.into_edits() {
            self.index.apply_edit(edit);
            self.tables.apply_edit(edit);
        }
        outcome
    }
}
