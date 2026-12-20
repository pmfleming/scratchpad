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

/// One step of an alignment: a line of `new` kept from `old` (at index
/// `new`), inserted, or a line of `old` deleted before line `new`.
#[derive(Clone, Copy)]
enum Step {
    Keep,
    Insert(usize),
    Delete(usize),
}

/// The steps from `old` to `new` with the fewest edits, last first, if at
/// most `max_edits` are needed (Myers' greedy algorithm, with its trace).
fn edit_steps(old: &Lines<'_>, new: &Lines<'_>, max_edits: usize) -> Option<Vec<Step>> {
    let (n, m) = (old.lines.len(), new.lines.len());
    let offset = max_edits + 1;
    let mut furthest = vec![0_usize; 2 * offset + 1];
    let mut trace: Vec<Vec<usize>> = Vec::new();
    for edits in 0..=max_edits {
        trace.push(furthest.clone());
        for diagonal in (offset - edits..=offset + edits).step_by(2) {
            let down = diagonal == offset - edits
                || (diagonal != offset + edits && furthest[diagonal - 1] < furthest[diagonal + 1]);
            let mut x = if down {
                furthest[diagonal + 1]
            } else {
                furthest[diagonal - 1] + 1
            };
            let mut y = (x + offset).checked_sub(diagonal)?;
            while x < n && y < m && same(old, new, x, y) {
                x += 1;
                y += 1;
            }
            furthest[diagonal] = x;
            if x >= n && y >= m {
                return Some(backtrack(&trace, offset, n, m));
            }
        }
    }
    None
}

/// The steps of the path the trace found to `(n, m)`, last first.
fn backtrack(trace: &[Vec<usize>], offset: usize, n: usize, m: usize) -> Vec<Step> {
    let mut steps = Vec::new();
    let (mut x, mut y) = (n, m);
    for (edits, furthest) in trace.iter().enumerate().rev() {
        let diagonal = x + offset - y;
        let down = edits == 0
            || diagonal == offset - edits
            || (diagonal != offset + edits && furthest[diagonal - 1] < furthest[diagonal + 1]);
        let previous = if down { diagonal + 1 } else { diagonal - 1 };
        let (start_x, start_y) = if edits == 0 {
            (0, 0)
        } else {
            let start_x = furthest[previous];
            (start_x, start_x + offset - previous)
        };
        let (after_x, after_y) = match (edits, down) {
            (0, _) => (0, 0),
            (_, true) => (start_x, start_y + 1),
            (_, false) => (start_x + 1, start_y),
        };
        while x > after_x && y > after_y {
            steps.push(Step::Keep);
            x -= 1;
            y -= 1;
        }
        if edits > 0 {
            steps.push(if down {
                Step::Insert(start_y)
            } else {
                Step::Delete(start_y)
            });
        }
        (x, y) = (start_x, start_y);
    }
    steps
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
