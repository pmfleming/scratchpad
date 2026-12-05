//! The fence index's entries, with the line shift of edits applied lazily.
//!
//! An edit that adds or removes lines moves every entry after it. Instead
//! of rewriting them, the entries are split in two at the last edit site:
//! a head, stored as they are, and a tail stored less one pending line
//! delta, which reading an entry adds back. Repeated edits in one place
//! change the delta only, in O(1); an edit somewhere else first moves the
//! split there, rewriting only the entries between the old and the new
//! split. Lookups stay one binary search (over the head, then the tail
//! with the delta added).
//!
//! Tail entries are stored with wrapping arithmetic, so a stored value may
//! be below the delta it is read with; only the line read back is
//! meaningful, and it is always a real line.
//!
//! An entry is stored as its line and the state after it, 16 bytes: the
//! state of the line itself follows from the state before it, which is the
//! previous entry's (see [`FenceMachine::line_state`]).
use super::FenceEntry;
use crate::app::domain::markdown::fence_machine::FenceMachine;

/// What is stored of one entry.
#[derive(Clone, Copy, Debug)]
struct Stored {
    line: usize,
    after: FenceMachine,
}

/// Bytes one entry takes.
pub(crate) const STORED_ENTRY_BYTES: usize = std::mem::size_of::<Stored>();

impl Stored {
    fn of(entry: FenceEntry) -> Self {
        Self {
            line: entry.line,
            after: entry.after,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct FenceEntries {
    entries: Vec<Stored>,
    /// Entries from this index on are stored less `tail_delta`.
    split: usize,
    tail_delta: isize,
}

impl FenceEntries {
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn capacity(&self) -> usize {
        self.entries.capacity()
    }

    pub(super) fn reserve_exact(&mut self, additional: usize) {
        self.entries.reserve_exact(additional);
    }

    /// Entry `index`, with its real line.
    pub(super) fn get(&self, index: usize) -> Option<FenceEntry> {
        let stored = *self.entries.get(index)?;
        let line = if index >= self.split {
            stored.line.wrapping_add_signed(self.tail_delta)
        } else {
            stored.line
        };
        let before = index
            .checked_sub(1)
            .and_then(|previous| self.entries.get(previous))
            .map_or(FenceMachine::Outside, |previous| previous.after);
        Some(FenceEntry {
            line,
            own: FenceMachine::line_state(before, stored.after),
            after: stored.after,
        })
    }

    /// Every entry, with its real line, in order.
    pub(super) fn iter(&self) -> impl Iterator<Item = FenceEntry> + '_ {
        (0..self.len()).filter_map(|index| self.get(index))
    }

    /// How many entries, from the first, have a line for which `before`
    /// holds (`before` holds for a prefix of the lines, as for
    /// `slice::partition_point`).
    pub(super) fn partition(&self, before: impl Fn(usize) -> bool) -> usize {
        let (head, tail) = self.entries.split_at(self.split.min(self.entries.len()));
        let in_head = head.partition_point(|entry| before(entry.line));
        if in_head < head.len() {
            return in_head;
        }
        let delta = self.tail_delta;
        in_head + tail.partition_point(|entry| before(entry.line.wrapping_add_signed(delta)))
    }

    /// Appends `entry` (its real line, after every entry's).
    pub(super) fn push(&mut self, entry: FenceEntry) {
        let mut stored = Stored::of(entry);
        // The end is always in the tail.
        stored.line = stored
            .line
            .wrapping_add_signed(self.tail_delta.wrapping_neg());
        self.entries.push(stored);
    }

    pub(super) fn truncate(&mut self, len: usize) {
        self.entries.truncate(len);
        self.split = self.split.min(self.entries.len());
        self.forget_empty_tail();
    }

    pub(super) fn clear(&mut self) {
        self.entries = Vec::new();
        self.split = 0;
        self.tail_delta = 0;
    }

    /// Moves the lines of the entries from `index` on by `delta`: O(1) when
    /// `index` is where the split already is.
    pub(super) fn shift_from(&mut self, index: usize, delta: isize) {
        if delta == 0 {
            return;
        }
        self.move_split(index);
        self.tail_delta += delta;
        self.forget_empty_tail();
    }

    /// Replaces entries `from..to` with `replacement` (real lines), which
    /// must keep the entries in line order.
    pub(super) fn splice(&mut self, from: usize, to: usize, replacement: Vec<FenceEntry>) {
        if from >= self.split {
            let delta = self.tail_delta.wrapping_neg();
            let stored = replacement.into_iter().map(|entry| {
                let mut stored = Stored::of(entry);
                stored.line = stored.line.wrapping_add_signed(delta);
                stored
            });
            self.entries.splice(from..to, stored);
        } else {
            self.move_split(to.max(self.split));
            let added = replacement.len();
            self.entries
                .splice(from..to, replacement.into_iter().map(Stored::of));
            self.split = self.split - (to - from) + added;
        }
        self.forget_empty_tail();
    }

    /// Puts the split at `index`, rewriting the entries between the old and
    /// the new split.
    fn move_split(&mut self, index: usize) {
        let index = index.min(self.entries.len());
        let delta = self.tail_delta;
        if index > self.split {
            for entry in &mut self.entries[self.split..index] {
                entry.line = entry.line.wrapping_add_signed(delta);
            }
        } else {
            for entry in &mut self.entries[index..self.split] {
                entry.line = entry.line.wrapping_add_signed(delta.wrapping_neg());
            }
        }
        count_rewritten(index.abs_diff(self.split));
        self.split = index;
        self.forget_empty_tail();
    }

    /// With no entry in the tail, its delta means nothing: start again at 0.
    fn forget_empty_tail(&mut self) {
        if self.split >= self.entries.len() {
            self.split = self.entries.len();
            self.tail_delta = 0;
        }
    }
}
#[cfg(test)]
thread_local! {
    static REWRITTEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts entries whose stored line an edit rewrote, for tests of what a
/// line shift costs; nothing outside tests.
fn count_rewritten(entries: usize) {
    #[cfg(test)]
    REWRITTEN.with(|count| count.set(count.get() + entries));
    #[cfg(not(test))]
    let _ = entries;
}

/// Entries rewritten on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_rewritten_entries() -> usize {
    REWRITTEN.with(|count| count.replace(0))
}
