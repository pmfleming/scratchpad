//! One look at a path. What was seen ages: see `alias_index`.
use super::{FilePath, encoding::encode, io, is_missing, tells_there_is_none};
use crate::app::platform::file_identity::{FileId, file_id};
use std::path::{Path, PathBuf};

/// Where a path leads, through symbolic links and `..`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// The one path of this place that has no links in it.
    Found(PathBuf),
    /// Nothing is there.
    Missing,
    /// The look failed, which says nothing about the path.
    Unknown(io::ErrorKind),
}

impl Place {
    /// Where `path` leads now.
    #[must_use]
    pub(crate) fn of(path: &FilePath) -> Self {
        if !path.as_path().is_absolute() {
            return Self::Unknown(io::ErrorKind::InvalidInput);
        }
        #[cfg(test)]
        super::probe_counts::note(|counts| &mut counts.canonicalized);
        match std::fs::canonicalize(path.as_path()) {
            Ok(place) => Self::Found(place),
            Err(error) if is_missing(error.kind()) => Self::Missing,
            Err(error) => Self::Unknown(error.kind()),
        }
    }

    /// The place, or else the spelling of `path`, whose place this is.
    #[must_use]
    pub(super) fn or_spelling<'a>(&'a self, path: &'a FilePath) -> &'a Path {
        match self {
            Self::Found(place) => place,
            Self::Missing | Self::Unknown(_) => path.as_path(),
        }
    }
}

/// Which file was at a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SeenFile {
    Identified(FileId),
    /// No file is there, or its filesystem has no identifiers. Such a path
    /// matches another only by leading to the same place.
    Unidentified,
    /// The look failed, which says nothing about the file.
    Unknown,
}

impl SeenFile {
    /// The file at `path`, which leads to `place`. It can be told even where
    /// the place could not, unless the path is relative: that names no file.
    fn at(path: &FilePath, place: &Place) -> Self {
        if !path.as_path().is_absolute() {
            return Self::Unknown;
        }
        match file_id(path.as_path()) {
            Ok(id) => Self::Identified(id),
            Err(error) => unidentified(place, error.kind()),
        }
    }
}

/// A path as it was just now: where it led and which file was there.
#[derive(Clone, Debug)]
pub(crate) struct ObservedPath {
    pub(super) path: FilePath,
    pub(super) place: Place,
    pub(super) file: SeenFile,
}

impl ObservedPath {
    #[must_use]
    pub(crate) fn new(path: &Path) -> Self {
        Self::look(FilePath::new(path))
    }

    /// Looks now at a path that was kept.
    #[must_use]
    pub(crate) fn again(path: &FilePath) -> Self {
        Self::look(path.clone())
    }

    fn look(path: FilePath) -> Self {
        #[cfg(test)]
        super::probe_counts::note(|counts| &mut counts.observed);
        let place = Place::of(&path);
        let file = SeenFile::at(&path, &place);
        Self { path, place, file }
    }

    /// This observation if it is of `path`, or else a new one.
    #[must_use]
    pub(crate) fn or_again(&self, path: &FilePath) -> Self {
        if self.path == *path {
            self.clone()
        } else {
            Self::again(path)
        }
    }

    #[must_use]
    pub(crate) fn path(&self) -> &FilePath {
        &self.path
    }

    #[must_use]
    pub(crate) fn place(&self) -> &Place {
        &self.place
    }

    /// `encoding::place_key` from this look.
    #[must_use]
    pub(crate) fn place_key(&self) -> String {
        encode(self.place.or_spelling(&self.path))
    }

    /// Nothing was there, so no other spelling can match this path.
    #[must_use]
    pub(crate) fn is_missing(&self) -> bool {
        self.place == Place::Missing && self.file == SeenFile::Unidentified
    }
}

/// What failing to read an identifier with `kind` says of a file at `place`.
fn unidentified(place: &Place, kind: io::ErrorKind) -> SeenFile {
    let is_answer = match place {
        Place::Found(_) => tells_there_is_none(kind),
        Place::Missing => is_missing(kind),
        Place::Unknown(_) => false,
    };
    if is_answer {
        SeenFile::Unidentified
    } else {
        SeenFile::Unknown
    }
}
