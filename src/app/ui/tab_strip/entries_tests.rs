use super::duplicate_name_counts;
use crate::app::domain::{BufferState, WorkspaceTab};

/// A case: its label, the tab names, and the duplicated names with their counts.
type Case = (
    &'static str,
    &'static [&'static str],
    &'static [(&'static str, usize)],
);

#[test]
fn only_names_more_than_one_tab_has_are_counted() {
    let cases: [Case; 4] = [
        ("no tabs", &[], &[]),
        ("all different", &["a.txt", "b.txt"], &[]),
        (
            "one name twice",
            &["a.txt", "b.txt", "a.txt"],
            &[("a.txt", 2)],
        ),
        (
            "two names repeated",
            &["c.md", "a.txt", "c.md", "a.txt", "c.md"],
            &[("a.txt", 2), ("c.md", 3)],
        ),
    ];
    for (case, names, expected) in cases {
        let tabs: Vec<_> = names
            .iter()
            .map(|name| {
                WorkspaceTab::new(BufferState::new((*name).to_owned(), String::new(), None))
            })
            .collect();
        let mut counts: Vec<_> = duplicate_name_counts(&tabs).into_iter().collect();
        counts.sort();
        let expected: Vec<_> = expected
            .iter()
            .map(|&(name, count)| (name.to_owned(), count))
            .collect();
        assert_eq!(counts, expected, "{case}");
    }
}
