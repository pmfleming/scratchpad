//! Which lines of a text differ from those of another: the lines both share
//! at the start and the end are trimmed, and the lines between are aligned
//! by a Myers diff over line hashes (a hash match is checked byte for
//! byte). The diff stops at a fixed amount of work; past it, the lines
//! between are one changed run.
use super::LineRun;
use rustc_hash::FxHasher;
use std::hash::{Hash, Hasher};

/// Most work the alignment does, in line comparisons (about the length of
/// the lines between times the edits found).
const MAX_WORK: usize = 64 << 20;
/// Most edits the alignment looks for: its trace holds about this squared.
const MAX_EDITS: usize = 1024;

/// How many items `old` and `new` share at their start, and then at their
/// end (not counting the start's again).
pub(crate) fn common_ends<T: PartialEq>(old: &[T], new: &[T]) -> (usize, usize) {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (prefix, suffix)
}

/// The runs of lines of `new` that differ from `old` (lines split at `\n`,
/// so a line's `\r` is part of it), and where lines of `old` were deleted.
pub(crate) fn changed_lines(old: &str, new: &str) -> Vec<LineRun> {
    let old: Vec<&str> = old.split('\n').collect();
    let new: Vec<&str> = new.split('\n').collect();
    let (prefix, suffix) = common_ends(&old, &new);
    let old = Lines::new(&old[prefix..old.len() - suffix]);
    let new = Lines::new(&new[prefix..new.len() - suffix]);
    let mut runs = Runs {
        runs: Vec::new(),
        offset: prefix,
    };
    if old.lines.is_empty() && new.lines.is_empty() {
        return runs.runs;
    }
    let max_edits = MAX_EDITS.min(MAX_WORK / (old.lines.len() + new.lines.len()));
    match edit_steps(&old, &new, max_edits) {
        Some(steps) => steps.into_iter().rev().for_each(|step| runs.push(step)),
        None => runs.runs.push(LineRun {
            start: prefix,
            len: new.lines.len(),
        }),
    }
    runs.runs
}

/// Lines and their hashes.
struct Lines<'a> {
    lines: &'a [&'a str],
    hashes: Vec<u64>,
}

impl<'a> Lines<'a> {
    fn new(lines: &'a [&'a str]) -> Self {
        let hash = |line: &&str| {
            let mut hasher = FxHasher::default();
            line.hash(&mut hasher);
            hasher.finish()
        };
        Self {
            lines,
            hashes: lines.iter().map(hash).collect(),
        }
    }
}

fn same(old: &Lines<'_>, new: &Lines<'_>, x: usize, y: usize) -> bool {
    old.hashes[x] == new.hashes[y] && old.lines[x] == new.lines[y]
}

/// One step of an alignment: a line of `new` kept from `old`, inserted (at
/// index `new`), or a line of `old` deleted before line `new`.
#[derive(Clone, Copy)]
enum Step {
    Keep,
    Insert(usize),
    Delete(usize),
}

/// The edit graph of two runs of lines, its diagonals numbered from
/// `offset - edits` to `offset + edits` (diagonal `x - y + offset`).
struct Graph<'a> {
    old: &'a Lines<'a>,
    new: &'a Lines<'a>,
    offset: usize,
}

impl Graph<'_> {
    /// Whether the furthest path on `diagonal` after `edits` edits comes
    /// down from the diagonal above (an insertion), not across (a deletion).
    fn down(&self, furthest: &[usize], diagonal: usize, edits: usize) -> bool {
        diagonal == self.offset - edits
            || (diagonal != self.offset + edits && furthest[diagonal - 1] < furthest[diagonal + 1])
    }

    /// The furthest x on `diagonal` with `edits` edits, its snake followed.
    fn reach(&self, furthest: &[usize], diagonal: usize, edits: usize) -> Option<usize> {
        let mut x = if self.down(furthest, diagonal, edits) {
            furthest[diagonal + 1]
        } else {
            furthest[diagonal - 1] + 1
        };
        let mut y = (x + self.offset).checked_sub(diagonal)?;
        let (n, m) = (self.old.lines.len(), self.new.lines.len());
        while x < n && y < m && same(self.old, self.new, x, y) {
            x += 1;
            y += 1;
        }
        Some(x)
    }

    /// Where the path on `diagonal` came from with `edits` edits, and the
    /// edit it took there.
    fn previous(
        &self,
        furthest: &[usize],
        diagonal: usize,
        edits: usize,
    ) -> ((usize, usize), Option<Step>) {
        if edits == 0 {
            return ((0, 0), None);
        }
        let down = self.down(furthest, diagonal, edits);
        let previous = if down { diagonal + 1 } else { diagonal - 1 };
        let x = furthest[previous];
        let y = x + self.offset - previous;
        let step = if down {
            Step::Insert(y)
        } else {
            Step::Delete(y)
        };
        ((x, y), Some(step))
    }

    /// The steps of the path the trace found to the end, last first.
    fn backtrack(&self, trace: &[Vec<usize>]) -> Vec<Step> {
        let mut steps = Vec::new();
        let (mut x, mut y) = (self.old.lines.len(), self.new.lines.len());
        for (edits, furthest) in trace.iter().enumerate().rev() {
            let (start, step) = self.previous(furthest, x + self.offset - y, edits);
            let after = match step {
                Some(Step::Insert(_)) => (start.0, start.1 + 1),
                Some(Step::Delete(_)) => (start.0 + 1, start.1),
                _ => start,
            };
            while x > after.0 && y > after.1 {
                steps.push(Step::Keep);
                x -= 1;
                y -= 1;
            }
            steps.extend(step);
            (x, y) = start;
        }
        steps
    }
}

/// The steps from `old` to `new` with the fewest edits, last first, if at
/// most `max_edits` are needed (Myers' greedy algorithm, with its trace).
fn edit_steps(old: &Lines<'_>, new: &Lines<'_>, max_edits: usize) -> Option<Vec<Step>> {
    let graph = Graph {
        old,
        new,
        offset: max_edits + 1,
    };
    let (n, m, offset) = (old.lines.len(), new.lines.len(), graph.offset);
    let mut furthest = vec![0_usize; 2 * offset + 1];
    let mut trace: Vec<Vec<usize>> = Vec::new();
    for edits in 0..=max_edits {
        trace.push(furthest.clone());
        for diagonal in (offset - edits..=offset + edits).step_by(2) {
            let x = graph.reach(&furthest, diagonal, edits)?;
            furthest[diagonal] = x;
            if x >= n && x + offset >= m + diagonal {
                return Some(graph.backtrack(&trace));
            }
        }
    }
    None
}

/// The runs an alignment's steps make, in order; `offset` lines were trimmed
/// from the start.
struct Runs {
    runs: Vec<LineRun>,
    offset: usize,
}

impl Runs {
    fn push(&mut self, step: Step) {
        let (line, len) = match step {
            Step::Keep => return,
            Step::Insert(line) => (self.offset + line, 1),
            Step::Delete(line) => (self.offset + line, 0),
        };
        match self.runs.last_mut() {
            Some(last) if last.start + last.len == line => last.len += len,
            _ => self.runs.push(LineRun { start: line, len }),
        }
    }
}

#[cfg(test)]
#[path = "line_diff_tests.rs"]
mod tests;
