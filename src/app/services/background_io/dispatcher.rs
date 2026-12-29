use super::types::{BackgroundIoRequest, BackgroundIoResult};
use super::worker::{LaneEndpoints, spawn_analysis_lane, spawn_path_lane, spawn_session_lane};
use crate::app::capacity_metrics::{self, BackgroundIoLane};
use crate::app::services::repaint::{RepaintSignal, WakeSender};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SendError, Sender, SyncSender, TrySendError};

/// Requests on the path lane while it still takes a text preparation, which is
/// offered again every frame until then. Everything else there is asked for
/// once, for a file or a step of the user, and is always taken: many files can
/// be checked or saved at once, and one that is refused is not asked for again.
const PATH_LANE_PREPARATION_BOUND: u64 = 8;
const SESSION_LANE_QUEUE_BOUND: usize = 2;
const ANALYSIS_LANE_QUEUE_BOUND: usize = 16;

pub(crate) struct BackgroundIoDispatcher {
    path_tx: Sender<BackgroundIoRequest>,
    session_tx: SyncSender<BackgroundIoRequest>,
    analysis_tx: SyncSender<BackgroundIoRequest>,
    lane_depths: Arc<LaneDepths>,
    repaint: RepaintSignal,
    results: WakeSender<BackgroundIoResult>,
}

#[derive(Default)]
pub(super) struct LaneDepths {
    path: AtomicU64,
    session: AtomicU64,
    analysis: AtomicU64,
}

impl LaneDepths {
    fn counter(&self, lane: BackgroundIoLane) -> &AtomicU64 {
        match lane {
            BackgroundIoLane::Path => &self.path,
            BackgroundIoLane::Session => &self.session,
            BackgroundIoLane::Analysis => &self.analysis,
        }
    }

    pub(super) fn increment(&self, lane: BackgroundIoLane) {
        let depth = self.counter(lane).fetch_add(1, Ordering::Relaxed) + 1;
        capacity_metrics::record_background_io_queue_depth(lane, depth as usize);
    }

    pub(super) fn decrement(&self, lane: BackgroundIoLane) {
        self.counter(lane).fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) struct BackgroundIoSendError {
    request: Box<BackgroundIoRequest>,
    lane: BackgroundIoLane,
    reason: &'static str,
    request_kind: &'static str,
}

impl BackgroundIoSendError {
    fn from_try_send_error(
        error: TrySendError<BackgroundIoRequest>,
        lane: BackgroundIoLane,
    ) -> Self {
        let (reason, request) = match error {
            TrySendError::Full(request) => ("full", request),
            TrySendError::Disconnected(request) => ("disconnected", request),
        };
        let request_kind = request.kind();
        Self {
            request: Box::new(request),
            lane,
            reason,
            request_kind,
        }
    }

    pub(crate) fn lane_name(&self) -> &'static str {
        lane_name(self.lane)
    }

    pub(crate) fn reason(&self) -> &'static str {
        self.reason
    }

    pub(crate) fn request_kind(&self) -> &'static str {
        self.request_kind
    }

    pub(crate) fn into_request(self) -> BackgroundIoRequest {
        *self.request
    }
}

impl BackgroundIoDispatcher {
    /// Detaches the analysis lane: later analysis requests queue on a fresh
    /// channel of the same bound, whose receiver the test serves itself.
    #[cfg(test)]
    pub(crate) fn hold_analysis_lane_for_test(&mut self) -> Receiver<BackgroundIoRequest> {
        let (analysis_tx, analysis_rx) = mpsc::sync_channel(ANALYSIS_LANE_QUEUE_BOUND);
        self.analysis_tx = analysis_tx;
        analysis_rx
    }

    /// Detaches the path lane: later requests queue for the test, which hands
    /// them to the lane by sending them on.
    #[cfg(test)]
    pub(crate) fn hold_path_lane_for_test(
        &mut self,
    ) -> (Receiver<BackgroundIoRequest>, Sender<BackgroundIoRequest>) {
        let (path_tx, held) = mpsc::channel();
        (held, std::mem::replace(&mut self.path_tx, path_tx))
    }

    /// Sends on what [`Self::hold_path_lane_for_test`] held, and holds no more.
    #[cfg(test)]
    pub(crate) fn release_path_lane_for_test(
        &mut self,
        held: &Receiver<BackgroundIoRequest>,
        lane: &Sender<BackgroundIoRequest>,
    ) {
        self.path_tx = lane.clone();
        for request in held.try_iter() {
            let _ = lane.send(request);
        }
    }

    pub(crate) fn bind_repaint(&self, ctx: &eframe::egui::Context) {
        self.repaint.bind(ctx);
    }
    pub(crate) fn repaint_signal(&self) -> RepaintSignal {
        self.repaint.clone()
    }
    /// For work outside the lanes: publishes a result like theirs.
    pub(crate) fn result_sender(&self) -> WakeSender<BackgroundIoResult> {
        self.results.clone()
    }
    pub(crate) fn notify_repaint(&self) {
        self.repaint.notify();
    }
    pub(crate) fn send(&self, request: BackgroundIoRequest) -> Result<(), BackgroundIoSendError> {
        // Increment BEFORE try_send so the receiving worker can never observe
        // a decrement before the corresponding increment (and underflow the
        // counter into u64::MAX). Roll back on failure.
        let lane = request.lane();
        self.lane_depths.increment(lane);
        self.try_send(lane, request).map_err(|error| {
            self.lane_depths.decrement(lane);
            if matches!(*error, TrySendError::Full(_)) {
                capacity_metrics::record_background_io_saturation(lane);
            }
            BackgroundIoSendError::from_try_send_error(*error, lane)
        })
    }

    /// Sends a request that is already counted in the depth of `lane`.
    fn try_send(
        &self,
        lane: BackgroundIoLane,
        request: BackgroundIoRequest,
    ) -> Result<(), Box<TrySendError<BackgroundIoRequest>>> {
        match lane {
            BackgroundIoLane::Path => {
                let is_preparation = matches!(request, BackgroundIoRequest::PrepareText { .. });
                let depth = self.lane_depths.path.load(Ordering::Relaxed);
                if is_preparation && depth > PATH_LANE_PREPARATION_BOUND {
                    return Err(Box::new(TrySendError::Full(request)));
                }
                let sent = self.path_tx.send(request);
                sent.map_err(|SendError(request)| Box::new(TrySendError::Disconnected(request)))
            }
            BackgroundIoLane::Session => self.session_tx.try_send(request).map_err(Box::new),
            BackgroundIoLane::Analysis => self.analysis_tx.try_send(request).map_err(Box::new),
        }
    }
}

pub(crate) fn spawn_background_io_worker() -> (BackgroundIoDispatcher, Receiver<BackgroundIoResult>)
{
    let (result_tx, result_rx) = mpsc::channel::<BackgroundIoResult>();
    let repaint = RepaintSignal::default();
    let result_tx = WakeSender::new(result_tx, repaint.clone());
    let (path_tx, path_rx) = mpsc::channel::<BackgroundIoRequest>();
    let (session_tx, session_rx) =
        mpsc::sync_channel::<BackgroundIoRequest>(SESSION_LANE_QUEUE_BOUND);
    let (analysis_tx, analysis_rx) =
        mpsc::sync_channel::<BackgroundIoRequest>(ANALYSIS_LANE_QUEUE_BOUND);

    let lane_depths = Arc::new(LaneDepths::default());
    spawn_path_lane(LaneEndpoints {
        request_rx: path_rx,
        result_tx: result_tx.clone(),
        lane_depths: Arc::clone(&lane_depths),
    });
    spawn_session_lane(LaneEndpoints {
        request_rx: session_rx,
        result_tx: result_tx.clone(),
        lane_depths: Arc::clone(&lane_depths),
    });
    spawn_analysis_lane(LaneEndpoints {
        request_rx: analysis_rx,
        result_tx: result_tx.clone(),
        lane_depths: Arc::clone(&lane_depths),
    });

    (
        BackgroundIoDispatcher {
            path_tx,
            session_tx,
            analysis_tx,
            lane_depths,
            repaint,
            results: result_tx,
        },
        result_rx,
    )
}

fn lane_name(lane: BackgroundIoLane) -> &'static str {
    match lane {
        BackgroundIoLane::Path => "path",
        BackgroundIoLane::Session => "session",
        BackgroundIoLane::Analysis => "analysis",
    }
}

#[cfg(test)]
mod tests {
    use super::{BackgroundIoDispatcher, BackgroundIoLane, BackgroundIoRequest, LaneDepths};
    use crate::app::domain::buffer::{BULK_TEXT_BYTES, PieceSource};
    use crate::app::domain::{BufferState, CursorRange, TextDocument, TextFormatMetadata};
    use crate::app::services::session_store::SessionStore;
    use std::sync::mpsc::Receiver;
    use std::sync::{Arc, mpsc};

    fn dispatcher_with_bounds(
        session_bound: usize,
        analysis_bound: usize,
    ) -> (
        BackgroundIoDispatcher,
        Receiver<BackgroundIoRequest>,
        Receiver<BackgroundIoRequest>,
        Receiver<BackgroundIoRequest>,
    ) {
        let (path_tx, path_rx) = mpsc::channel();
        let (session_tx, session_rx) = mpsc::sync_channel(session_bound);
        let (analysis_tx, analysis_rx) = mpsc::sync_channel(analysis_bound);
        (
            BackgroundIoDispatcher {
                path_tx,
                session_tx,
                analysis_tx,
                lane_depths: Arc::new(LaneDepths::default()),
                repaint: super::RepaintSignal::default(),
                results: super::WakeSender::new(mpsc::channel().0, super::RepaintSignal::default()),
            },
            path_rx,
            session_rx,
            analysis_rx,
        )
    }

    fn load(request_id: u64) -> BackgroundIoRequest {
        BackgroundIoRequest::LoadPaths {
            request_id,
            requests: Vec::new(),
            streaming: false,
        }
    }

    /// The preparation of a paste that is too large for the UI thread.
    fn preparation(store: &SessionStore) -> BackgroundIoRequest {
        let mut buffer = BufferState::new("paste".into(), String::new(), None);
        let text = "x".repeat(BULK_TEXT_BYTES);
        assert!(buffer.queue_text_preparation(
            vec![(0..0, text)],
            CursorRange::default(),
            None,
            PieceSource::Paste,
            None,
        ));
        BackgroundIoRequest::PrepareText {
            request_id: 0,
            buffer_id: buffer.id,
            session_store: store.clone(),
            request: Box::new(buffer.take_text_preparation().unwrap()),
        }
    }

    #[test]
    fn send_reports_full_lane_without_losing_request() {
        let directory = tempfile::tempdir().unwrap();
        let (dispatcher, _path_rx, _session_rx, _analysis_rx) = dispatcher_with_bounds(0, 1);
        let request = BackgroundIoRequest::RestoreSession {
            request_id: 7,
            session_store: SessionStore::new(directory.path().to_path_buf()),
        };

        let error = dispatcher.send(request).unwrap_err();

        assert_eq!(error.lane_name(), "session");
        assert_eq!(error.reason(), "full");
        assert_eq!(error.request_kind(), "restore_session");
        assert!(matches!(
            error.into_request(),
            BackgroundIoRequest::RestoreSession { request_id: 7, .. }
        ));
    }

    #[test]
    fn path_lane_takes_every_file_and_makes_only_preparations_wait() {
        let directory = tempfile::tempdir().unwrap();
        let store = SessionStore::new(directory.path().to_path_buf());
        let (dispatcher, path_rx, _session_rx, _analysis_rx) = dispatcher_with_bounds(1, 1);
        assert!(dispatcher.send(preparation(&store)).is_ok());
        for request_id in 1..=100 {
            assert!(dispatcher.send(load(request_id)).is_ok());
        }
        let refused = dispatcher.send(preparation(&store)).unwrap_err();
        assert_eq!(refused.reason(), "full");
        assert!(matches!(
            refused.into_request(),
            BackgroundIoRequest::PrepareText { .. }
        ));

        let waiting: Vec<_> = path_rx.try_iter().collect();
        assert_eq!(waiting.len(), 101);
        for _ in waiting {
            dispatcher.lane_depths.decrement(BackgroundIoLane::Path);
        }
        assert!(dispatcher.send(preparation(&store)).is_ok());

        drop(path_rx);
        let error = dispatcher.send(load(9)).unwrap_err();
        assert_eq!(
            (error.lane_name(), error.reason()),
            ("path", "disconnected")
        );
        assert!(matches!(
            error.into_request(),
            BackgroundIoRequest::LoadPaths { request_id: 9, .. }
        ));
    }

    #[test]
    fn send_reports_disconnected_lane_without_losing_request() {
        let directory = tempfile::tempdir().unwrap();
        let (dispatcher, _path_rx, session_rx, _analysis_rx) = dispatcher_with_bounds(1, 1);
        drop(session_rx);
        let request = BackgroundIoRequest::RestoreSession {
            request_id: 9,
            session_store: SessionStore::new(directory.path().to_path_buf()),
        };

        let error = dispatcher.send(request).unwrap_err();

        assert_eq!(error.lane_name(), "session");
        assert_eq!(error.reason(), "disconnected");
        assert_eq!(error.request_kind(), "restore_session");
        assert!(matches!(
            error.into_request(),
            BackgroundIoRequest::RestoreSession { request_id: 9, .. }
        ));
    }

    #[test]
    fn analysis_requests_route_to_analysis_lane() {
        let (dispatcher, path_rx, session_rx, analysis_rx) = dispatcher_with_bounds(1, 1);
        let document = TextDocument::new("alpha".to_owned());
        let snapshot = document.snapshot();
        let format = TextFormatMetadata::utf8_for_new_file("alpha");

        assert!(
            dispatcher
                .send(BackgroundIoRequest::RefreshTextMetadata {
                    request_id: 11,
                    buffer_id: 3,
                    revision: 4,
                    snapshot,
                    format,
                })
                .is_ok()
        );

        assert!(path_rx.try_recv().is_err());
        assert!(session_rx.try_recv().is_err());
        assert!(matches!(
            analysis_rx.try_recv().unwrap(),
            BackgroundIoRequest::RefreshTextMetadata {
                request_id: 11,
                buffer_id: 3,
                revision: 4,
                ..
            }
        ));
    }
}
