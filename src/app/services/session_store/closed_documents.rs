//! The documents no tab holds, for searching their last text. The structure
//! of a few is restored at a time and their text is read as it is searched,
//! so that saves of the open tabs get their turn in between.
use super::SessionStore;
use crate::app::domain::buffer::PieceTreeLite;
use crate::app::path_identity::{FilePath, encoding};
use futures_lite::future::block_on;
use std::io;
use std::path::PathBuf;

/// The documents and files the open tabs hold.
#[derive(Clone, Debug, Default)]
pub(crate) struct OpenDocuments {
    pub(crate) ids: Vec<String>,
    pub(crate) files: Vec<FilePath>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClosedDocument {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) path: Option<PathBuf>,
    /// When it was closed, or edited last if that was not recorded.
    pub(crate) closed_at_unix_seconds: i64,
}

impl SessionStore {
    /// The closed documents with text, the latest closed first.
    pub(crate) fn closed_documents(&self, open: OpenDocuments) -> io::Result<Vec<ClosedDocument>> {
        // Looked at here, so that the database does not wait for a slow disk.
        let places = open.files.iter().map(encoding::place_key).collect();
        self.worker()?
            .call(move |db| block_on(db.closed_documents(&open.ids, &places)))
    }

    /// The text of each of `ids`, or why it cannot be had. One that was
    /// forgotten since it was listed is `None`.
    pub(crate) fn closed_texts(
        &self,
        ids: Vec<String>,
    ) -> io::Result<Vec<io::Result<Option<PieceTreeLite>>>> {
        self.worker()?
            .call(move |db| block_on(db.closed_texts(&ids)))
    }
}
