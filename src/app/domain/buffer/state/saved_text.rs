use super::DocumentSnapshot;
use std::io;

/// The decoded text a document was last synchronised with on disk: enough to
/// tell whether another text is the same one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SavedText {
    pub(super) digest: String,
    /// The length of the text the digest was made of; a text of another
    /// length needs no comparison. Unknown when only the digest was kept.
    pub(super) bytes: Option<usize>,
    /// The document may hold this text again and is too long to be compared
    /// on the UI thread. It counts as changed until the comparison is done.
    pub(super) comparison_due: bool,
}

impl SavedText {
    pub(crate) fn new(digest: String, bytes: Option<usize>) -> Self {
        Self {
            digest,
            bytes,
            comparison_due: false,
        }
    }

    pub(crate) fn of(snapshot: &DocumentSnapshot) -> io::Result<Self> {
        let digest = snapshot.try_content_digest()?;
        Ok(Self::new(digest, Some(snapshot.len_bytes())))
    }

    pub(crate) fn digest(&self) -> &str {
        &self.digest
    }
}
