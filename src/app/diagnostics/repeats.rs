//! Keeps an event that happens over and over from filling the log: it is
//! written the first time, and then the 10th, 100th, 1,000th…
use super::model::AppDiagnostic;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Events remembered at once; several can take turns.
const REMEMBERED: usize = 32;
/// An event that has not happened for this long is news again.
const NEWS_AFTER: Duration = Duration::from_mins(10);

#[derive(Debug, Default)]
pub(super) struct Repeats {
    /// The one that happened last is at the back.
    events: VecDeque<Repeated>,
}

#[derive(Debug)]
struct Repeated {
    event: AppDiagnostic,
    times: u64,
    last: Instant,
}

impl Repeats {
    /// Counts `event`, and says how often it has happened if it is to be
    /// written this time.
    pub(super) fn count(&mut self, event: &AppDiagnostic, now: Instant) -> Option<u64> {
        let known = self.events.iter().position(|e| e.event.is_same_as(event));
        let before = known
            .and_then(|index| self.events.remove(index))
            .filter(|known| now.duration_since(known.last) < NEWS_AFTER);
        let mut repeated = before.unwrap_or_else(|| Repeated {
            event: event.clone(),
            times: 0,
            last: now,
        });
        repeated.times += 1;
        repeated.last = now;
        let times = repeated.times;
        self.events.push_back(repeated);
        if self.events.len() > REMEMBERED {
            self.events.pop_front();
        }
        (times == 10_u64.pow(times.ilog10())).then_some(times)
    }
}
