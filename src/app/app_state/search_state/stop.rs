//! Why a search ends without every match, and how its threads learn of it.
use crate::app::services::search::SearchProgram;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// Why a search, or its part over one file, stopped early.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SearchStop {
    /// A newer query replaced this one. Nothing is reported.
    Cancelled,
    /// There are more matches than the result limit.
    LimitReached,
    /// Text could not be read, for the reason given. Matches found elsewhere
    /// are not the whole answer, so none are reported.
    Failed(String),
}

pub(crate) type Searched<T> = Result<T, SearchStop>;

impl From<std::io::Error> for SearchStop {
    fn from(error: std::io::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

impl SearchStop {
    /// Why the matcher gave up part of the way through a text: it does so at
    /// the result limit and when told that the query was replaced.
    pub(super) fn of_matcher(program: &SearchProgram) -> Self {
        if program.result_limit_exceeded() {
            Self::LimitReached
        } else {
            Self::Cancelled
        }
    }

    /// Names the file whose text could not be read.
    pub(super) fn in_file(self, label: &str) -> Self {
        match self {
            Self::Failed(cause) => Self::Failed(format!("Could not search {label}: {cause}")),
            stop => stop,
        }
    }
}

/// Tells every thread of one search to stop, and keeps the first failure:
/// the others may stop for that, for the limit or for a new query meanwhile,
/// none of which may hide it.
#[derive(Default)]
pub(super) struct StopSignal {
    raised: AtomicBool,
    failure: OnceLock<String>,
}

impl StopSignal {
    pub(super) fn raise(&self, stop: SearchStop) {
        if let SearchStop::Failed(cause) = stop {
            let _ = self.failure.set(cause);
        }
        self.raised.store(true, Ordering::Relaxed);
    }

    pub(super) fn is_raised(&self) -> bool {
        self.raised.load(Ordering::Relaxed)
    }

    /// The outcome once every thread has stopped: the first failure if there
    /// was one, else `outcome`.
    pub(super) fn conclude<T>(self, outcome: Searched<T>) -> Searched<T> {
        match self.failure.into_inner() {
            Some(cause) => Err(SearchStop::Failed(cause)),
            None => outcome,
        }
    }
}
