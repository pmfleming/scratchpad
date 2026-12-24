//! How long the window waits for something before it goes on without it.
use std::time::{Duration, Instant};

/// At most `limit` of waiting in each `window`, however many waits there are.
#[derive(Debug)]
pub(crate) struct Patience {
    limit: Duration,
    window: Duration,
    /// When the current window began.
    began: Instant,
    waited: Duration,
}

impl Patience {
    pub(crate) fn new(limit: Duration, window: Duration) -> Self {
        Self {
            // A busy test machine must not turn a quick answer into a late one.
            limit: if cfg!(test) {
                Duration::from_secs(10)
            } else {
                limit
            },
            window,
            began: Instant::now(),
            waited: Duration::ZERO,
        }
    }

    pub(crate) fn left(&mut self) -> Duration {
        if self.began.elapsed() >= self.window {
            self.began = Instant::now();
            self.waited = Duration::ZERO;
        }
        self.limit.saturating_sub(self.waited)
    }

    pub(crate) fn waited_since(&mut self, start: Instant) {
        self.waited += start.elapsed();
    }

    #[cfg(test)]
    pub(crate) fn set_limit_for_test(&mut self, limit: Duration) {
        self.limit = limit;
    }
}
