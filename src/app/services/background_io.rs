mod dispatcher;
mod types;
mod worker;

pub(crate) use dispatcher::{
    BackgroundIoDispatcher, BackgroundIoSendError, spawn_background_io_worker,
};
pub(crate) use types::{
    BackgroundIoRequest, BackgroundIoResult, ColdFileShellResult, LineBaseline, LoadedPathResult,
    OutstandingFenceBatch, PathLoadRequest, RestoredTabResult, SaveError,
};
#[cfg(test)]
pub(crate) use worker::{AnalysisLaneForTest, serve_analysis_request_for_test};
