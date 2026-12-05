//! Reading a chunk's body only when it is already in memory.
use super::{Chunk, State};
use std::sync::Arc;

impl Chunk {
    /// The body if it is in memory now (pending, cached or pinned by any
    /// reader), without reading the store, waiting for a read in progress or
    /// recording a fault.
    pub(crate) fn resident_body(&self) -> Option<Arc<String>> {
        match &*self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            State::Pending(body) => Some(body.clone()),
            State::Committed { resident, .. } => resident.upgrade(),
        }
    }
}
