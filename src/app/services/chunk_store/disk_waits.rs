//! Reads the disk has not answered yet. None of them is given up: a slow disk
//! says nothing about the text. They are shown instead.
use crate::app::services::repaint::RepaintSignal;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// A read is shown when it takes longer than this.
pub(crate) const SHOWN_AFTER: Duration = Duration::from_millis(250);
/// A wait that is over stays shown for this long: the window may have stood
/// still during all of it.
const SHOWN_AFTERWARDS: Duration = Duration::from_secs(5);

/// What there is to say about the disk now, and when that may change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiskWait {
    /// A read has only just begun.
    Begun {
        shown_in: Duration,
    },
    Waiting,
    /// The disk answered after `took`.
    Over {
        took: Duration,
        shown_for: Duration,
    },
}

/// The reads of one store that are not answered yet.
#[derive(Clone, Default)]
pub(super) struct DiskWaits {
    shared: Arc<Shared>,
    /// The disk answers nothing while a test holds this for writing.
    #[cfg(test)]
    pub(super) answers: Arc<std::sync::RwLock<()>>,
}
#[derive(Default)]
struct Shared {
    reads: Mutex<Reads>,
    repaint: RepaintSignal,
}
#[derive(Default)]
struct Reads {
    next: u64,
    /// When each unanswered read began, the oldest first.
    began: BTreeMap<u64, Instant>,
    /// The end and the length of the last slow read.
    slow: Option<(Instant, Duration)>,
}

/// One read; it is answered, or given up with its reader, when this is dropped.
pub(super) struct OutstandingRead {
    waits: DiskWaits,
    id: u64,
}

impl DiskWaits {
    fn reads(&self) -> MutexGuard<'_, Reads> {
        self.shared
            .reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
    pub(super) fn begin(&self) -> OutstandingRead {
        let mut reads = self.reads();
        let id = reads.next;
        reads.next += 1;
        reads.began.insert(id, Instant::now());
        drop(reads);
        OutstandingRead {
            waits: self.clone(),
            id,
        }
    }
    pub(super) fn bind_repaint(&self, ctx: &eframe::egui::Context) {
        self.shared.repaint.bind(ctx);
    }
    /// Has the window look at [`Self::now`] again.
    pub(super) fn announce(&self) {
        self.shared.repaint.notify();
    }
    pub(super) fn now(&self) -> Option<DiskWait> {
        let reads = self.reads();
        let oldest = reads.began.values().next().map(Instant::elapsed);
        if oldest.is_some_and(|waited| waited >= SHOWN_AFTER) {
            return Some(DiskWait::Waiting);
        }
        let over = reads.slow.and_then(|(ended, took)| {
            let shown_for = SHOWN_AFTERWARDS.checked_sub(ended.elapsed())?;
            Some(DiskWait::Over { took, shown_for })
        });
        over.or_else(|| {
            let shown_in = SHOWN_AFTER.saturating_sub(oldest?);
            Some(DiskWait::Begun { shown_in })
        })
    }
}

impl Drop for OutstandingRead {
    fn drop(&mut self) {
        let mut reads = self.waits.reads();
        let Some(began) = reads.began.remove(&self.id) else {
            return;
        };
        let took = began.elapsed();
        if took < SHOWN_AFTER {
            return;
        }
        reads.slow = Some((Instant::now(), took));
        drop(reads);
        // The same words each time, so that the log thins them out.
        log::warn!("the disk took longer than 250 ms to read stored text");
        self.waits.announce();
    }
}

#[cfg(test)]
mod tests {
    use super::{DiskWait, DiskWaits, Duration, Instant, SHOWN_AFTER, SHOWN_AFTERWARDS};

    fn began_earlier(waits: &DiskWaits, by: Duration) -> super::OutstandingRead {
        let read = waits.begin();
        let earlier = Instant::now().checked_sub(by).unwrap();
        waits.reads().began.insert(read.id, earlier);
        read
    }

    #[test]
    fn a_slow_read_is_shown_while_it_lasts_and_a_while_afterwards() {
        let waits = DiskWaits::default();
        assert_eq!(waits.now(), None);
        let quick = waits.begin();
        assert!(matches!(
            waits.now(),
            Some(DiskWait::Begun { shown_in }) if shown_in <= SHOWN_AFTER
        ));
        drop(quick);
        assert_eq!(waits.now(), None, "a quick read leaves nothing to say");

        let slow = began_earlier(&waits, Duration::from_secs(2));
        let quick = waits.begin();
        assert_eq!(waits.now(), Some(DiskWait::Waiting));
        drop(slow);
        let over = |shown_for: Duration, took: Duration| {
            shown_for <= SHOWN_AFTERWARDS && took >= Duration::from_secs(2)
        };
        assert!(matches!(
            waits.now(),
            Some(DiskWait::Over { took, shown_for }) if over(shown_for, took)
        ));
        drop(quick);
        let ended = Instant::now().checked_sub(SHOWN_AFTERWARDS).unwrap();
        waits.reads().slow = Some((ended, Duration::from_secs(2)));
        assert_eq!(waits.now(), None);
    }
}
