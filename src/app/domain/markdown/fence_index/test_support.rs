//! Index queries and resets that only tests use.
use super::entries::FenceEntries;
use super::{FenceEntry, FenceIndex, FenceIndexStatus, FenceMachine, FenceState, line_state};

impl FenceIndex {
    /// Fence state of `line`; a binary search over the fence lines.
    #[must_use]
    pub(crate) fn state_at(&self, line: usize) -> FenceState {
        if line >= self.frontier {
            return FenceState::Unknown;
        }
        let index = self.entries.partition(|entry_line| entry_line <= line);
        line_state(
            index
                .checked_sub(1)
                .and_then(|index| self.entries.get(index)),
            line,
        )
    }

    /// The fence lines above the frontier, in line order.
    pub(crate) fn entries(&self) -> impl Iterator<Item = FenceEntry> + '_ {
        self.entries.iter()
    }

    /// Entries it has room for, which it charges for.
    #[must_use]
    pub(crate) fn entry_capacity(&self) -> usize {
        self.entries.capacity()
    }

    /// Changes whenever any answer of [`Self::state_at`] may have changed:
    /// edits, scan progress, resets. Unique across all indexes.
    #[must_use]
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Forgets everything: every line unknown, any scan cancelled.
    pub(crate) fn reset(&mut self) {
        self.cancel_scan();
        self.entries.clear();
        self.charge();
        self.frontier = 0;
        self.frontier_machine = FenceMachine::Outside;
        self.status = FenceIndexStatus::Pending;
        self.bump_edit_generation();
    }
}

impl FenceEntries {
    /// Every entry, with its real line, in order.
    pub(super) fn iter(&self) -> impl Iterator<Item = FenceEntry> + '_ {
        (0..self.len()).filter_map(|index| self.get(index))
    }
}
