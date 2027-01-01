//! Names of files, and what is at them.
//!
//! [`FilePath`] is a name: it is compared by its spelling, without the disk,
//! and can be kept. Whether two names lead to one file is a question about
//! this moment: [`FilePath::compare`] answers it for two, and
//! [`alias_index`] for many, from one [`ObservedPath`] of each.
pub(crate) mod alias_index;
pub(crate) mod encoding;
mod observed;
#[cfg(test)]
pub(crate) mod probe_counts;
use super::platform::file_identity::same_file;
pub(crate) use observed::{ObservedPath, Place};
use std::{
    ffi::{OsStr, OsString},
    io,
    path::Path,
};

/// The absolute path of a file as it was spelled: a name to keep and look up,
/// which says nothing about what is there.
///
/// Two are equal if they are spelled the same, byte for byte. `a` and `./a`,
/// or `A` and `a`, are different names even where they lead to one file.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct FilePath(OsString);

/// Whether two names lead to one file, from a look at both just now.
///
/// Either can lead elsewhere a moment later; this is not a lock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathMatch {
    /// One spelling, whatever is there, or two that lead to the same place.
    SameLocation,
    /// Two places that hold the same file, such as hard links.
    SameFile,
    /// Two files, or a name with no file: that is the file of no other name.
    Different,
    /// A look failed, so they could be one file.
    Unknown,
}

impl PathMatch {
    /// The two are known to be one file. Not being able to tell is `false`
    /// here; where that matters, match on the variants.
    #[must_use]
    pub(crate) fn is_confirmed(self) -> bool {
        matches!(self, Self::SameLocation | Self::SameFile)
    }
}

impl FilePath {
    /// `path` as the current directory anchors it. Without that directory a
    /// relative path stays relative, and is confirmed to match nothing.
    #[must_use]
    pub(crate) fn new(path: &Path) -> Self {
        if path.is_absolute() {
            return Self(path.into());
        }
        let anchored = std::env::current_dir().map(|base| base.join(path));
        Self(anchored.map_or_else(|_| path.into(), OsString::from))
    }

    #[must_use]
    pub(crate) fn as_path(&self) -> &Path {
        Path::new(&self.0)
    }

    /// Whether the two lead to one file now. Equal spellings are answered
    /// without the disk.
    #[must_use]
    pub(crate) fn compare(&self, other: &Self) -> PathMatch {
        #[cfg(test)]
        probe_counts::note(|counts| &mut counts.compared);
        if !(self.as_path().is_absolute() && other.as_path().is_absolute()) {
            return PathMatch::Unknown;
        }
        if self == other {
            return PathMatch::SameLocation;
        }
        match (Place::of(self), Place::of(other)) {
            (Place::Missing, _) | (_, Place::Missing) => PathMatch::Different,
            (Place::Unknown(_), _) | (_, Place::Unknown(_)) => PathMatch::Unknown,
            (Place::Found(left), Place::Found(right)) if is_spelled_same(&left, &right) => {
                PathMatch::SameLocation
            }
            (Place::Found(_), Place::Found(_)) => self.compare_files(other),
        }
    }

    /// Compares the files at two places while both are held open.
    fn compare_files(&self, other: &Self) -> PathMatch {
        #[cfg(test)]
        probe_counts::note(|counts| &mut counts.identities);
        match same_file(self.as_path(), other.as_path()) {
            Ok(true) => PathMatch::SameFile,
            Ok(false) => PathMatch::Different,
            Err(error) if tells_there_is_none(error.kind()) => PathMatch::Different,
            Err(_) => PathMatch::Unknown,
        }
    }

    /// Whether the two are known to lead to one file now.
    #[must_use]
    pub(crate) fn is_same_file(&self, other: &Self) -> bool {
        self.compare(other).is_confirmed()
    }
}

/// Whether two paths are known to lead to one file now.
#[must_use]
pub(crate) fn paths_match(left: &Path, right: &Path) -> bool {
    FilePath::new(left).is_same_file(&FilePath::new(right))
}

/// `Path` equality would pass over a `.` and a doubled separator.
fn is_spelled_same(left: &Path, right: &Path) -> bool {
    let [left, right]: [&OsStr; 2] = [left.as_os_str(), right.as_os_str()];
    left == right
}

/// Whether failing to look at a file with `kind` means that it is missing.
fn is_missing(kind: io::ErrorKind) -> bool {
    matches!(kind, io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

/// Whether failing to identify a file with `kind` is itself an answer: it is
/// gone, or its filesystem has no identifiers and so no second names.
fn tells_there_is_none(kind: io::ErrorKind) -> bool {
    is_missing(kind) || kind == io::ErrorKind::Unsupported
}

#[cfg(test)]
mod tests;
