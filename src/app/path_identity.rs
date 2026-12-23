//! Native pathname ownership and short-lived observations of physical identity.
pub(crate) mod alias_index;
pub(crate) mod encoding;
#[cfg(test)]
pub(crate) mod probe_counts;
use std::{
    hash::{Hash, Hasher},
    io,
    path::{Path, PathBuf},
};

/// How a comparison pathname was obtained. Failure is retained, never lowercased
/// or converted lossily into a supposedly canonical identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathResolution {
    Resolved,
    Unresolved(io::ErrorKind),
    /// Even an absolute fallback could not be constructed.
    Unanchored(io::ErrorKind),
}

/// Evidence from a fresh comparison, not a persistent file identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathMatch {
    /// The same absolute pathname, including an exactly spelled missing target.
    SameLocation,
    /// Two simultaneously open handles identify the same file.
    SameFile,
    Different,
    /// Resolution or identity inspection failed; no alias match is established.
    Uncertain,
}

impl PathMatch {
    #[must_use]
    pub(crate) fn is_match(self) -> bool {
        matches!(self, Self::SameLocation | Self::SameFile)
    }
}

/// A native pathname key for an index, with explicit resolution evidence.
///
/// Equality/hash compare the exact anchored request spelling, not physical identity.
/// The original absolute request is retained so decisions can recheck symlinks
/// and replacements rather than trust this cached observation. No case folding,
/// lossy Unicode conversion, or lexical `..` simplification is performed.
///
/// For example, two existing hard-link paths have distinct keys but `compare`
/// returns `SameFile`. Missing `note` and `./note` remain uncertain; repeating
/// exactly the same absolute missing path yields `SameLocation`. That result
/// describes pathname ownership, not the existence or identity of a file.
#[derive(Clone, Debug)]
pub(crate) struct CanonicalPathKey {
    requested: PathBuf,
    comparison: PathBuf,
    resolution: PathResolution,
}

impl PartialEq for CanonicalPathKey {
    fn eq(&self, other: &Self) -> bool {
        self.requested.as_os_str() == other.requested.as_os_str()
    }
}
impl Eq for CanonicalPathKey {}
impl Hash for CanonicalPathKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.requested.as_os_str().hash(state);
    }
}

impl CanonicalPathKey {
    /// Anchor relative paths to the current directory before filesystem lookup.
    #[must_use]
    pub(crate) fn from_path(path: &Path) -> Self {
        if path.is_absolute() {
            return Self::resolve(path.to_owned());
        }
        match std::env::current_dir() {
            Ok(base) => Self::from_path_at(path, &base),
            Err(error) => Self {
                requested: path.to_owned(),
                comparison: path.to_owned(),
                resolution: PathResolution::Unanchored(error.kind()),
            },
        }
    }

    /// Use a caller's known absolute base. Windows drive-relative/root-relative
    /// inputs that cannot be anchored by joining remain explicitly unanchored.
    #[must_use]
    pub(crate) fn from_path_at(path: &Path, base: &Path) -> Self {
        Self::resolve(base.join(path))
    }

    fn resolve(requested: PathBuf) -> Self {
        if !requested.is_absolute() {
            return Self {
                comparison: requested.clone(),
                requested,
                resolution: PathResolution::Unanchored(io::ErrorKind::InvalidInput),
            };
        }
        #[cfg(test)]
        probe_counts::note(|counts| &mut counts.canonicalized);
        let (comparison, resolution) = match std::fs::canonicalize(&requested) {
            Ok(path) => (path, PathResolution::Resolved),
            Err(error) => (requested.clone(), PathResolution::Unresolved(error.kind())),
        };
        Self {
            requested,
            comparison,
            resolution,
        }
    }

    #[must_use]
    /// The resolved pathname or fallback spelling, accompanied by `resolution`.
    /// Use only as an index hint; `compare` re-observes the original requests.
    pub(crate) fn as_path(&self) -> &Path {
        &self.comparison
    }

    /// Absolute spelling supplied by the caller, before symlink resolution.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn requested_path(&self) -> &Path {
        &self.requested
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn resolution(&self) -> PathResolution {
        self.resolution
    }

    /// Recheck both original requests. Identity handles live only for this check;
    /// neither inode numbers nor Windows file IDs are retained in session state.
    #[must_use]
    pub(crate) fn compare(&self, other: &Self) -> PathMatch {
        compare_requests(&self.requested, &other.requested)
    }

    /// Deliberate ownership policy: exact absolute location or verified alias.
    /// An uncertain comparison never redirects an open to a different spelling.
    #[must_use]
    pub(crate) fn matches(&self, other: &Self) -> bool {
        self.compare(other).is_match()
    }
}

/// Compare current pathname ownership, including verified physical aliases.
/// Filesystem changes after the check remain possible; this is not a lock.
#[must_use]
pub(crate) fn paths_match(left: &Path, right: &Path) -> bool {
    compare_requests(&absolute(left), &absolute(right)).is_match()
}

/// The path as the current directory anchors it. Without that directory a
/// relative path stays relative, and so matches nothing.
fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_owned();
    }
    std::env::current_dir().map_or_else(|_| path.to_owned(), |base| base.join(path))
}

/// Observes both requests now, unless their spelling already decides: one
/// absolute spelling names one place whatever the filesystem holds there.
fn compare_requests(left: &Path, right: &Path) -> PathMatch {
    #[cfg(test)]
    probe_counts::note(|counts| &mut counts.compared);
    if left.as_os_str() == right.as_os_str() {
        return if left.is_absolute() {
            PathMatch::SameLocation
        } else {
            PathMatch::Uncertain
        };
    }
    let left = CanonicalPathKey::resolve(left.to_owned());
    let right = CanonicalPathKey::resolve(right.to_owned());
    if matches!(left.resolution, PathResolution::Unanchored(_))
        || matches!(right.resolution, PathResolution::Unanchored(_))
    {
        return PathMatch::Uncertain;
    }
    if left.resolution == PathResolution::Resolved
        && right.resolution == PathResolution::Resolved
        && left.comparison.as_os_str() == right.comparison.as_os_str()
    {
        return PathMatch::SameLocation;
    }
    #[cfg(test)]
    probe_counts::note(|counts| &mut counts.identities);
    match super::platform::file_identity::same_file(&left.requested, &right.requested) {
        Ok(true) => PathMatch::SameFile,
        Ok(false) => PathMatch::Different,
        Err(_) => PathMatch::Uncertain,
    }
}

#[cfg(test)]
mod tests;
