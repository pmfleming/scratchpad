//! What path comparisons cost, counted for tests only: a timing at 1,000 files
//! can look fine and still be quadratic. Not compiled into any timed build.
use std::cell::Cell;

/// Path work done on this thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PathProbes {
    /// Calls of `CanonicalPathKey::compare`.
    pub(crate) compared: usize,
    /// Paths canonicalized (a walk of every component), for a new key or
    /// again inside a comparison.
    pub(crate) canonicalized: usize,
    /// Identity checks: each opens and stats both files.
    pub(crate) identities: usize,
    /// Files looked at once for an `AliasIndex`: a stat each.
    pub(crate) observed: usize,
}

impl PathProbes {
    /// Filesystem observations made: one per canonicalization and look, and
    /// two opens and two stats per identity check.
    pub(crate) fn filesystem(self) -> usize {
        self.canonicalized + self.observed + 4 * self.identities
    }
}

thread_local! {
    static PROBES: Cell<PathProbes> = const {
        Cell::new(PathProbes { compared: 0, canonicalized: 0, identities: 0, observed: 0 })
    };
}

pub(super) fn note(counter: impl FnOnce(&mut PathProbes) -> &mut usize) {
    let mut counts = PROBES.get();
    *counter(&mut counts) += 1;
    PROBES.set(counts);
}

/// The path work done on this thread since the last call.
pub(crate) fn take() -> PathProbes {
    PROBES.take()
}
