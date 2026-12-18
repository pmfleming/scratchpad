//! Failure-only RAM admission; committed cache and ordinary owned originals are excluded.
use serde::{Deserialize, Serialize};
const MIB: u64 = 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FailureRamBudget {
    pub(crate) bytes: u64,
    pub(crate) automatic: bool,
}
impl Default for FailureRamBudget {
    fn default() -> Self {
        Self::for_total(total_memory())
    }
}
impl FailureRamBudget {
    fn for_total(total: u64) -> Self {
        Self {
            bytes: (total / 4).max(256 * MIB).min(total),
            automatic: true,
        }
    }
    /// Refresh automatic defaults and clamp overrides when moving between machines.
    #[must_use]
    pub(crate) fn at_startup(self) -> Self {
        let total = total_memory();
        if self.automatic {
            Self::for_total(total)
        } else {
            Self {
                bytes: self.bytes.clamp(64 * MIB, total.max(64 * MIB)),
                automatic: false,
            }
        }
    }
}
#[must_use]
pub(crate) fn total_memory() -> u64 {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    let bytes = system.total_memory();
    if bytes == 0 { 2 * 1024 * MIB } else { bytes }
}
#[cfg(test)]
mod tests {
    use super::{FailureRamBudget, MIB, total_memory};
    #[test]
    fn automatic_uses_total_memory_and_overrides_are_clamped() {
        assert_eq!(FailureRamBudget::for_total(2 * 1024 * MIB).bytes, 512 * MIB);
        assert_eq!(FailureRamBudget::for_total(512 * MIB).bytes, 256 * MIB);
        assert!(
            FailureRamBudget {
                bytes: u64::MAX,
                automatic: false
            }
            .at_startup()
            .bytes
                <= total_memory()
        );
        assert_eq!(
            FailureRamBudget {
                bytes: 0,
                automatic: false
            }
            .at_startup()
            .bytes,
            64 * MIB
        );
    }
}

#[cfg(test)]
mod admission_tests {
    use crate::app::services::chunk_store::{ChunkStoreHandle, Health};
    use std::{io, sync::Arc};
    #[test]
    fn lowered_bulk_budget_blocks_without_discarding_accepted_bodies() {
        let store = ChunkStoreHandle::unavailable("test".into());
        store.set_health(Health::Healthy);
        let accepted = store.seal(Arc::new("accepted".into()), 1);
        store.set_failure_limit(4);
        assert_eq!(
            store.admission_observation().pending_flow_threshold_bytes,
            4
        );
        assert_eq!(
            store.wait_for_capacity_while(|| false).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(store.pending_bytes(), 8);
        assert_eq!(&*accepted.load(false, false).unwrap(), "accepted");
    }
    #[test]
    fn failure_limit_refuses_bulk_without_losing_accepted_text_and_reaps_only_abandoned_chunks() {
        let store = ChunkStoreHandle::unavailable("full disk".into());
        store.set_failure_limit(12);
        store.set_other_ram_bytes(3);
        let accepted = store.seal(Arc::new("accepted".into()), 1);
        assert_eq!(store.ram_only_bytes(), 11);
        assert_eq!(
            store.check_bulk_capacity(2).unwrap_err().kind(),
            io::ErrorKind::OutOfMemory
        );
        let typing = store.seal(Arc::new("typing is always accepted".into()), 1);
        assert!(store.ram_only_bytes() > 12);
        assert_eq!(&*accepted.load(false, true).unwrap(), "accepted");
        drop(typing);
        store.reap_abandoned();
        assert_eq!(store.ram_only_bytes(), 11);
        store.set_health(Health::Healthy);
        assert!(store.check_bulk_capacity(1024 * 1024).is_ok());
        assert_eq!(&*accepted.load(false, true).unwrap(), "accepted");
    }
}

#[cfg(test)]
mod concurrency_tests {
    use crate::app::services::chunk_store::ChunkStoreHandle;
    use std::sync::{Arc, Barrier};
    #[test]
    fn concurrent_bulk_admission_is_atomic_and_pending_aliases_keep_their_body() {
        let store = ChunkStoreHandle::unavailable("injected".into());
        store.set_failure_limit(64 * 1024);
        let barrier = Arc::new(Barrier::new(8));
        let threads = (0..8)
            .map(|owner| {
                let store = store.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    store.seal_bulk(Arc::new("x".repeat(16 * 1024)), owner)
                })
            })
            .collect::<Vec<_>>();
        let accepted = threads
            .into_iter()
            .filter_map(|thread| thread.join().unwrap().ok())
            .collect::<Vec<_>>();
        assert_eq!(accepted.len(), 4);
        assert_eq!(store.pending_bytes(), 64 * 1024);
        let alias = accepted[0].for_owner(99);
        drop(accepted);
        store.reap_abandoned();
        assert_eq!(store.pending_bytes(), 16 * 1024);
        assert_eq!(alias.load(false, false).unwrap().len(), 16 * 1024);
        drop(alias);
        store.reap_abandoned();
        assert_eq!(store.pending_bytes(), 0);
    }
}
