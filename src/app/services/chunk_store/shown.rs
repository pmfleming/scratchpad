//! Text for a frame of the window. A frame waits for it a moment, which is
//! enough for a disk that is well, and otherwise goes on without it. The read
//! goes on too, and wakes the window when the text is there.
use super::{Chunk, ChunkReference, Core, LoadClaim, State, paused_or};
use crate::app::services::patience::Patience;
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

/// Text that comes a little late is less of a nuisance than text that goes
/// and comes back. A longer wait shows as a window that hangs.
const PATIENCE: Duration = Duration::from_millis(100);
const PATIENCE_WINDOW: Duration = Duration::from_secs(1);

pub(super) struct FrameReads {
    patience: Mutex<Patience>,
    /// Reads that frames went on without. No frame waits until they are over:
    /// the disk is not well.
    late: AtomicUsize,
}

impl Default for FrameReads {
    fn default() -> Self {
        Self {
            patience: Mutex::new(Patience::new(PATIENCE, PATIENCE_WINDOW)),
            late: AtomicUsize::new(0),
        }
    }
}

impl FrameReads {
    pub(super) fn patience(&self) -> MutexGuard<'_, Patience> {
        self.patience.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn wait_left(&self) -> Duration {
        if self.late.load(Ordering::Acquire) > 0 {
            Duration::ZERO
        } else {
            self.patience().left()
        }
    }
    pub(super) fn late_read_ended(&self) {
        self.late.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Chunk {
    /// The text, or `None` when the frame goes on without it. A failed read
    /// is recorded as by [`Self::load`].
    pub(crate) fn load_for_frame(self: &Arc<Self>) -> io::Result<Option<Arc<String>>> {
        if let Some(body) = self.resident_body() {
            return Ok(Some(body));
        }
        let Some(core) = self.core.upgrade() else {
            return self.load(false, true).map(Some);
        };
        let began = Instant::now();
        let left = core.frame_reads.wait_left();
        let loaded = self.load_within(&core, left);
        core.frame_reads.patience().waited_since(began);
        loaded
    }

    fn load_within(
        self: &Arc<Self>,
        core: &Arc<Core>,
        left: Duration,
    ) -> io::Result<Option<Arc<String>>> {
        let deadline = Instant::now() + left;
        let mut state = self.lock_state();
        loop {
            match self.try_claim(&mut state, true) {
                Some(LoadClaim::Ready(body)) => return Ok(Some(body)),
                Some(LoadClaim::Read(reference)) => {
                    drop(state);
                    return self.read_until(core, &reference, deadline);
                }
                // Somebody else reads it.
                None => {}
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() && state.go_on_without(core) {
                return Ok(None);
            }
            let changed = self.changed.wait_timeout(state, left);
            state = changed.unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    fn read_until(
        self: &Arc<Self>,
        core: &Core,
        reference: &ChunkReference,
        deadline: Instant,
    ) -> io::Result<Option<Arc<String>>> {
        let (reply, answer) = mpsc::sync_channel(1);
        let chunk = Arc::clone(self);
        let done = Box::new(move |result| chunk.finish_frame_read(result, &reply));
        reference.epoch.start(reference, done);
        let left = deadline.saturating_duration_since(Instant::now());
        match answer.recv_timeout(left) {
            Ok(result) => result.map(Some),
            Err(RecvTimeoutError::Disconnected) => {
                Err(io::Error::other("text read ended without an answer"))
            }
            Err(RecvTimeoutError::Timeout) if self.lock_state().go_on_without(core) => Ok(None),
            // Answered in between.
            Err(RecvTimeoutError::Timeout) => answer.try_recv().ok().transpose(),
        }
    }

    /// Runs on the reader. The frame that still waits is answered first: it
    /// takes a read that is over for one with an answer.
    fn finish_frame_read(
        &self,
        result: io::Result<Arc<String>>,
        reply: &mpsc::SyncSender<io::Result<Arc<String>>>,
    ) {
        let result = result.map_err(|cause| paused_or(&self.core, cause));
        if let Err(cause) = &result {
            self.record_read_fault(cause);
        }
        if let (Ok(body), Some(core)) = (&result, self.core.upgrade()) {
            self.cache_body(&core, true, body.clone());
        }
        let answer = match &result {
            Ok(body) => Ok(body.clone()),
            Err(cause) => Err(io::Error::new(cause.kind(), cause.to_string())),
        };
        let _ = reply.try_send(answer);
        self.finish_load(&result);
    }

    fn lock_state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    /// Has the end of the running read wake the window; `false` when it has
    /// ended.
    fn go_on_without(&mut self, core: &Core) -> bool {
        let Self::Committed {
            loading: true,
            late,
            ..
        } = self
        else {
            return false;
        };
        if !*late {
            *late = true;
            core.frame_reads.late.fetch_add(1, Ordering::AcqRel);
        }
        true
    }
}
