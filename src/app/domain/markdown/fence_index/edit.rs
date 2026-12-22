//! Keeping the index current across edits, without reading text: a
//! [`FenceEdit`](super::super::FenceEdit) carries the classification of the
//! edited lines and what the index needs of their neighbours.
use super::super::fence_edit::NextLine;
use super::super::fence_line::LineClass;
use super::{FenceEntry, FenceIndex, FenceIndexStatus, LinesEdit, shifted};
use crate::app::domain::markdown::fence_machine::FenceMachine;

impl FenceIndex {
    /// Forgets everything from `line` on; the scan resumes there.
    pub(super) fn rescan_from(&mut self, line: usize) {
        if line >= self.frontier {
            self.edit_past_frontier(line);
            return;
        }
        let (line, machine) = self.exact_resume(line);
        self.cancel_scan();
        self.truncate_from(line);
        self.frontier = line;
        self.frontier_machine = machine;
        self.status = FenceIndexStatus::Pending;
        self.bump_edit_generation();
    }

    /// The machine entering line `first`: its stored state, with the flags
    /// the entries leave out recovered from the line before it (`previous`,
    /// as the edit read it), or not known without it.
    fn machine_entering(&self, first: usize, previous: Option<&LineClass>) -> FenceMachine {
        let Some(before) = first.checked_sub(1) else {
            return FenceMachine::START;
        };
        let at = self.canonical_entering(first);
        match previous {
            Some(class) => FenceMachine::resolved(self.canonical_entering(before), class, at),
            None => at.without_context(),
        }
    }

    pub(super) fn replace_lines(&mut self, edit: &LinesEdit<'_>) {
        let first = edit.first;
        if first >= self.frontier {
            self.edit_past_frontier(first);
            return;
        }
        let Some(new_last) = (first + edit.new_lines.len()).checked_sub(1) else {
            self.rescan_from(first);
            return;
        };
        let entering = self.machine_entering(first, edit.previous);
        let old_last = first.saturating_add(edit.removed_breaks);
        let Some((replacement, machine)) = replacement_entries(entering, first, edit.new_lines)
        else {
            // A line whose step needs the line before, which the edit could
            // not read: the scan settles it.
            self.rescan_from(first);
            return;
        };
        let unchanged_after =
            old_last < self.frontier && self.tail_unchanged(old_last, machine, edit.next_line);
        let tail_start = self.entries.partition(|entry_line| entry_line <= old_last);
        let head_end = self.entries.partition(|entry_line| entry_line < first);
        if unchanged_after {
            let delta = new_last as isize - old_last as isize;
            self.entries.shift_from(tail_start, delta);
            self.frontier = shifted(self.frontier, delta).unwrap_or(new_last + 1);
            if let Some(scan) = self.scan.as_mut() {
                scan.line_offset += delta;
            }
        } else {
            self.cancel_scan();
            self.entries.truncate(tail_start);
            self.frontier = new_last + 1;
            self.frontier_machine = machine;
            self.status = FenceIndexStatus::Pending;
        }
        let removed = tail_start.min(self.entries.len()).saturating_sub(head_end);
        let freed = removed > replacement.len();
        if !self.splice_entries(head_end, tail_start, replacement) {
            // No room for the new fence lines: forget from the edit on.
            self.cancel_scan();
            self.truncate_from(first);
            self.frontier = first;
            self.frontier_machine = entering;
            self.status = FenceIndexStatus::OverBudget;
        } else if freed && self.status == FenceIndexStatus::OverBudget {
            // The edit gave back room that the stopped scan lacked: one
            // retry, as for an edit of the line it stopped on.
            self.status = FenceIndexStatus::Pending;
        }
        self.bump_edit_generation();
    }

    /// Whether the old lines after the edited ones keep their entries: the
    /// machine leaving the edited lines (`machine`) leads into line
    /// `old_last + 1` (old numbering) as the old machine did. The flags the
    /// entries leave out may differ from the old ones; they matter only to
    /// what the next line makes of the state, so that line (`next`, as the
    /// edit read it) is run through and compared with its entry. A next line
    /// too long to read whole is taken as unchanged only where its start
    /// decides it whatever the flags.
    fn tail_unchanged(
        &self,
        old_last: usize,
        machine: FenceMachine,
        next: Option<&NextLine>,
    ) -> bool {
        let next_line = old_last + 1;
        if next_line == self.frontier {
            return machine == self.frontier_machine
                || (!self.frontier_machine.has_context()
                    && machine.canonical() == self.frontier_machine.canonical());
        }
        let old = self.canonical_entering(next_line);
        if machine.canonical() != old {
            return false;
        }
        let class = match next {
            Some(NextLine::Whole(class)) => class,
            Some(NextLine::Start(class)) => return machine.decided_by_start(class),
            None => return false,
        };
        let mut new = machine;
        if new.try_advance(class).is_err() {
            return false;
        }
        let stored = self
            .entry_before(next_line + 1)
            .filter(|entry| entry.line == next_line)
            .map(|entry| entry.after);
        new.new_entry(old) == stored
    }

    /// Replaces entries `from..to` with `replacement`; false (and nothing
    /// changed) when the budget has no room for the new entries.
    fn splice_entries(&mut self, from: usize, to: usize, replacement: Vec<FenceEntry>) -> bool {
        let to = to.min(self.entries.len());
        let removed = to.saturating_sub(from);
        if replacement.len() > removed
            && self.admit(replacement.len() - removed) < replacement.len() - removed
        {
            return false;
        }
        self.entries.splice(from, to, replacement);
        true
    }

    fn truncate_from(&mut self, line: usize) {
        let keep = self.entries.partition(|entry_line| entry_line < line);
        self.entries.truncate(keep);
    }

    /// An edit from `line` on, at or past the frontier. One at the frontier
    /// of a scan that stopped there (a read failure or the memory budget;
    /// a reset is a rescan from line 0) changed the text the scan stopped
    /// on, so it may be tried once more. Nothing else retries a stopped
    /// scan, apart from switching Markdown on again
    /// ([`Self::clear_failure`]), so a failure that persists costs one
    /// attempt per change, never one per frame.
    fn edit_past_frontier(&mut self, line: usize) {
        if line == self.frontier {
            self.clear_failure();
        }
        self.limit_scan(line);
    }

    /// An edit at or after `line` (current numbering), which is at or past
    /// the frontier: lines before it are unchanged, so the running scan's
    /// results stay valid only above it.
    fn limit_scan(&mut self, line: usize) {
        let Some(scan) = self.scan.as_mut() else {
            return;
        };
        let Some(scan_line) = shifted(line, -scan.line_offset) else {
            self.cancel_scan();
            self.status = FenceIndexStatus::Pending;
            return;
        };
        scan.valid_below = scan.valid_below.min(scan_line);
        scan.control.stop_at(scan.valid_below);
    }
}

/// The entries of the edited lines `new_lines`, from line `first` on, read
/// from `entering`, and the machine leaving them; `None` where a step needs
/// flags `entering` does not know.
fn replacement_entries(
    entering: FenceMachine,
    first: usize,
    new_lines: &[LineClass],
) -> Option<(Vec<FenceEntry>, FenceMachine)> {
    let mut machine = entering;
    let mut entries = Vec::new();
    for (offset, class) in new_lines.iter().enumerate() {
        entries.extend(machine.try_entry_for_line(first + offset, class).ok()?);
    }
    Some((entries, machine))
}
