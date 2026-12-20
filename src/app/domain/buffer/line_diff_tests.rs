//! The changed lines are the fewest that explain the difference, past the
//! work limit one run; the shared start and end are found once for both
//! this and the disk comparison.
use super::{LineRun, changed_lines, common_ends};

fn runs(old: &str, new: &str) -> Vec<(usize, usize)> {
    let runs = changed_lines(old, new);
    runs.iter().map(|run| (run.start, run.len)).collect()
}

/// A case: its label, the old and new texts, and the runs.
type Case = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(usize, usize)],
);

#[test]
fn each_difference_marks_the_lines_of_the_new_text() {
    let cases: [Case; 10] = [
        ("equal", "a\nb\nc", "a\nb\nc", &[]),
        ("a line inserted", "a\nb\nc", "a\nx\nb\nc", &[(1, 1)]),
        ("a line deleted", "a\nb\nc", "a\nc", &[(1, 0)]),
        ("a line replaced", "a\nb\nc", "a\nx\nc", &[(1, 1)]),
        ("the last line deleted", "a\nb", "a", &[(1, 0)]),
        ("CRLF against LF", "a\r\nb\r\nc", "a\r\nb\nc", &[(1, 1)]),
        ("an empty file", "", "a\nb", &[(0, 2)]),
        ("emptied", "a\nb", "", &[(0, 1)]),
        (
            "two places",
            "a\nb\nc\nd\ne",
            "x\nb\nc\nd\ny\ne",
            &[(0, 1), (4, 1)],
        ),
        (
            "a repeated line inserted",
            "a\na\nb",
            "a\na\na\nb",
            &[(2, 1)],
        ),
    ];
    for (label, old, new, expected) in cases {
        assert_eq!(runs(old, new), expected, "{label}");
    }
}

#[test]
fn past_the_work_limit_the_lines_between_are_one_run() {
    let old: Vec<String> = (0..3_000).map(|line| format!("line {line}")).collect();
    let mut new = old.clone();
    for line in (1..new.len() - 1).step_by(2) {
        new[line] = format!("changed {line}");
    }
    let (old, new) = (old.join("\n"), new.join("\n"));
    assert_eq!(
        runs(&old, &new),
        [(1, 2_997)],
        "one run from the first change to the last"
    );
}

/// The length of the longest common subsequence of `old` and `new`.
fn common_lines(old: &[&str], new: &[&str]) -> usize {
    let mut row = vec![0; new.len() + 1];
    for a in old {
        let mut diagonal = 0;
        for (j, b) in new.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if a == b {
                diagonal + 1
            } else {
                above.max(row[j])
            };
            diagonal = above;
        }
    }
    row[new.len()]
}

#[test]
fn the_unmarked_lines_are_a_longest_common_subsequence() {
    let mut seed = 0x2545_f491_u32;
    let mut next = |range: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % range
    };
    for case in 0..500 {
        let mut text = || -> String {
            let lines = next(12);
            let line = |_| ["a", "b", "c", ""][next(4) as usize];
            (0..lines).map(line).collect::<Vec<_>>().join("\n")
        };
        let (old, new) = (text(), text());
        let marked: Vec<LineRun> = changed_lines(&old, &new);
        let new_lines: Vec<&str> = new.split('\n').collect();
        let old_lines: Vec<&str> = old.split('\n').collect();
        let kept: Vec<&str> = (0..new_lines.len())
            .filter(|line| {
                !marked
                    .iter()
                    .any(|run| (run.start..run.start + run.len).contains(line))
            })
            .map(|line| new_lines[line])
            .collect();
        assert_eq!(
            common_lines(&old_lines, &kept),
            kept.len(),
            "case {case}: the kept lines are in the old text in order: {old:?} {new:?}"
        );
        assert_eq!(
            kept.len(),
            common_lines(&old_lines, &new_lines),
            "case {case}: as many as can be kept: {old:?} {new:?}"
        );
    }
}

#[test]
fn the_shared_ends_do_not_overlap() {
    assert_eq!(common_ends(&[1, 2, 1], &[1, 2, 1]), (3, 0));
    assert_eq!(common_ends(&[1, 1], &[1, 1, 1]), (2, 0));
    assert_eq!(common_ends(&[1, 2, 3], &[1, 9, 3]), (1, 1));
}
