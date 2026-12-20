//! The edit logs a document keeps while a feature needs them, behind one
//! pointer: without either, a document is no larger than before they
//! existed (tabs hold their documents by value and are moved when reordered
//! or restored) and an edit costs one `Option` check.
use super::fence_log::FenceEditLog;
use super::save_delta::SaveDelta;

#[derive(Clone, Default)]
pub(crate) struct EditLogs {
    /// While Markdown is on; see `fence_log`.
    pub(super) fence: Option<FenceEditLog>,
    /// While unsaved changes are shown; see `save_delta`.
    pub(super) save: Option<SaveDelta>,
}

impl EditLogs {
    pub(super) fn fence(logs: Option<&Self>) -> Option<&FenceEditLog> {
        logs?.fence.as_ref()
    }

    pub(super) fn fence_mut(logs: &mut Option<Box<Self>>) -> Option<&mut FenceEditLog> {
        logs.as_deref_mut()?.fence.as_mut()
    }

    pub(super) fn save(logs: Option<&Self>) -> Option<&SaveDelta> {
        logs?.save.as_ref()
    }

    pub(super) fn save_mut(logs: &mut Option<Box<Self>>) -> Option<&mut SaveDelta> {
        logs.as_deref_mut()?.save.as_mut()
    }

    /// The logs, made when the first one starts.
    pub(super) fn start(logs: &mut Option<Box<Self>>) -> &mut Self {
        logs.get_or_insert_with(Box::default)
    }

    /// Stops a log through `stop`; the box goes with the last one, and a
    /// document without any allocates nothing.
    pub(super) fn stop(logs: &mut Option<Box<Self>>, stop: impl FnOnce(&mut Self)) {
        if let Some(kept) = logs.as_deref_mut() {
            stop(kept);
            if kept.fence.is_none() && kept.save.is_none() {
                *logs = None;
            }
        }
    }
}
