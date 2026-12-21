//! The container tracker against a reference model: CommonMark's block
//! algorithm, as far as the machine follows it, written separately in
//! JavaScript and checked against commonmark.js on millions of documents.
//! The model's labels for 2,000 generated documents are in
//! `container_vectors.txt`, one line per seed: a letter per line, then a
//! heading mark per line.
//!
//! Letters: `O` top-level prose, `T` a top-level fenced block, `C` a fenced
//! block in a container, `P` prose in a container, `K` top-level indented
//! code, `U` unknown. Heading marks: `h` a heading in a container.
use super::support::{metrics_guard, reference_states, scanned, states};
use crate::app::domain::markdown::FenceState;

/// The documents the model labelled, made the way it made them.
mod generated {
    const STARTS: &[&str] = &[
        "", "", "", "", " ", "  ", "   ", "    ", "     ", "      ", "        ", "\t", "> ", ">",
        "> > ", ">  ", ">   ", ">     ",
    ];
    const MARKS: &[&str] = &[
        "", "", "", "", "", "- ", "- ", "* ", "+ ", "1. ", "1. ", "2. ", "10. ", "1) ", "-   ",
        "-     ", "-\t", "1.\t", "-", "2.", "> ", "- - ", "- 1. ", "1. - ", "> - ",
    ];
    const BODIES: &[&str] = &[
        "[a]: /u",
        "[b]: <x> \"t\"",
        "<![CDATA[",
        "]]>",
        "<!x",
        ">",
        "a > b",
        "<?x ?>",
        "<p>",
        "<td>",
        "</p>",
        "<source>",
        "<Pre>",
        "<PRE ",
        "<x-y a=\"1\" b>",
        "<a\tb=c>",
        "=",
        "-",
        "- ",
        "* ",
        "  text",
        "    text",
        "      text",
        "10. x",
        "0. x",
        "01. x",
        "123456789. x",
        "1234567890. x",
        "\tx",
        " \tx",
        "~~~ `",
        "``` `",
        "`````",
        "~~~~~",
        "text",
        "text",
        "text",
        "more text",
        "**bold** x",
        "```",
        "```",
        "```",
        "```rust",
        "~~~",
        "~~~~",
        "````",
        "# h",
        "## h",
        "---",
        "***",
        "* * *",
        "- - -",
        "___",
        "===",
        "--",
        "<pre>",
        "</pre>",
        "<pre>x</pre>",
        "<div>",
        "</div>",
        "<!--",
        "-->",
        "<!-- c -->",
        "<?php",
        "?>",
        "<span>",
        "<img src=\"x\">",
        "<https://a.b>",
        "< 5 ms",
        "<script>",
        "</script>",
        "<!DOCTYPE html>",
        "",
        "",
        "",
        "|a|",
        "|-|",
        "2024 was",
        "--flag",
        "*x*",
        "[a]: /u",
        "<a href=\"x\">y</a> z",
        "<br>",
        "<details>",
        "<textarea>",
        "`code`",
    ];

    /// The model's generator: a linear congruential sequence, each draw a
    /// fraction of 2^32.
    struct Draws(u32);

    impl Draws {
        fn next(&mut self) -> u32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            self.0
        }

        fn below(&mut self, count: usize) -> usize {
            ((u64::from(self.next()) * count as u64) >> 32) as usize
        }

        fn pick(&mut self, items: &[&'static str]) -> &'static str {
            items[self.below(items.len())]
        }
    }

    /// Document `seed`, of at most `lines + 1` lines.
    pub(super) fn document(seed: u32, lines: usize) -> String {
        let mut draws = Draws(seed);
        let count = 2 + draws.below(lines);
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            if f64::from(draws.next()) / 4_294_967_296.0 < 0.18 {
                out.push(String::new());
                continue;
            }
            let start = draws.pick(STARTS);
            let mark = draws.pick(MARKS);
            let body = draws.pick(BODIES);
            out.push(format!("{start}{mark}{body}"));
        }
        out.join("\n")
    }
}

/// The state the index gives a line the model labels `label`, `heading`
/// its heading mark: fenced code is code wherever it is, and indented code
/// is not Markdown.
fn expected(label: char, heading: char) -> char {
    match (label, heading) {
        ('O', _) => 'O',
        ('T' | 'C', _) => 'I',
        ('P', 'h') => 'H',
        ('P', _) => 'P',
        _ => 'U',
    }
}

fn letters(text: &str) -> String {
    let (index, _) = scanned(text);
    let lines = text.split('\n').count();
    let found = states(&index, lines);
    assert_eq!(found, reference_states(text), "index and reference agree");
    found
        .iter()
        .map(|state| match state {
            FenceState::Outside => 'O',
            FenceState::Inside { .. } => 'I',
            FenceState::Contained { heading: false } => 'P',
            FenceState::Contained { heading: true } => 'H',
            FenceState::Unknown => 'U',
        })
        .collect()
}

fn check(text: &str, labels: &str, headings: &str) {
    let expected: String = labels
        .chars()
        .zip(headings.chars().chain(std::iter::repeat('.')))
        .map(|(label, heading)| expected(label, heading))
        .collect();
    assert_eq!(letters(text), expected, "{text:?} (model: {labels})");
}

#[test]
fn generated_documents_match_the_reference_model() {
    let _metrics = metrics_guard();
    let vectors = include_str!("container_vectors.txt");
    let mut seeds = 0;
    for (seed, line) in (1..).zip(vectors.lines()) {
        let (labels, headings) = line.split_once(' ').unwrap_or((line, ""));
        check(&generated::document(seed, 12), labels, headings);
        seeds += 1;
    }
    assert_eq!(seeds, 2000);
}

/// The cases the design was made for, with the model's labels.
#[test]
fn named_cases_match_the_reference_model() {
    let _metrics = metrics_guard();
    for (text, labels) in [
        // A list item's text starting with `**`, `*`, a digit or `-` is not
        // a nested list.
        ("- **a**: x\n  ```rust\n  code\n  ```\n\n# H", "PCCCPO"),
        (
            "- *x*\n  ```\n  c\n  ```\n- 2024 was\n  ```\n  c\n  ```\n- --flag\n  ```\n  c\n  ```\n# H",
            "PCCCPCCCPCCCO",
        ),
        (
            "- - a\n    ```\n    c\n    ```\n  ```\n  c\n  ```\n# H",
            "PCCCCCCO",
        ),
        // HTML right after a list item is a block, never a continuation.
        ("- item\n<pre>\n\n# NOT A HEADING\n", "PUUUU"),
        (
            "- x\n<pre>\n~~~\n</pre>\n\n~~~\n\n|a|\n|-|\n\n~~~\n",
            "PUUUOTTTTTTO",
        ),
        ("* x\n <br>\n````\n# h\n\n# h", "PPTTTT"),
        // Ordered items not numbered 1.
        ("1. A\n\n2. B\n   ```\n   y\n   ```\n\n# H", "PPPCCCPO"),
        ("Text\n2. x\n   ```\n   y\n   ```\n# H", "OOTTTO"),
        ("Text\n\n2. x\n   ```\n   y\n   ```\n# H", "OOPCCCO"),
        // Tabs after markers.
        (
            "-\tStep\n\t```\n\tx\n\t```\n\n1.\tTwo\n    ```\n    x\n    ```\n# H",
            "PCCCPPCCCO",
        ),
        // A fence indented less than its item's text ends the item.
        ("1. Step\n  ```\n  x\n  ```\n\n# H", "PTTTOO"),
        // HTML that ends on its line, or later.
        (
            "<?xml version=\"1.0\"?>\n# a\n<!DOCTYPE html>\n# b\n<pre>x</pre>\n# c\n<script>..</script>\n# d",
            "OOOOOOOO",
        ),
        (
            "<!--\n# no\n\n```\n-->\n# yes\n<pre>\n\n# no\n</pre>\n# yes",
            "UUUUUOUUUUO",
        ),
        // Thematic breaks are not list items.
        (
            "* * *\n# a\n- - -\n# b\n- item\n- - -\n# c\n___\n# d",
            "OOOOPOOOO",
        ),
        // A block quote cannot continue lazily into a fence.
        ("> q\n\n  ```rust\n  x\n  ```\n\n# H", "PPTTTOO"),
        // Text starting with `<` that is not HTML.
        (
            "see\n<https://a.b>\n# a\n<a@b.c>\n# b\n< 5 ms\n```\ncode\n```\n# c",
            "OOOOOOTTTO",
        ),
        // A heading ends a list item.
        ("- item\n# Heading\ntext", "POO"),
        // A nested item's marker four or more columns in.
        (
            "1. a\n    - ```\n      code\n      ```\n      para\nlazy\n   ```\n   code\n# heading\n```\n**code**\n```\n",
            "PCCCPPCCOTTTO",
        ),
        (
            "> quote\nlazy\n> more\n\ntext\n- item\nlazy\n- two\n  ```\n  c\n  ```\ndone",
            "PPPPOPPPCCCO",
        ),
        (
            "- a\n\n      code **x**\n\n  back **y**\n\n    top code\n\ntext",
            "PPUUPPPPO",
        ),
        // Unsure after a possible underline, until a line proves the state.
        (
            "a\n===\n2. x\n   y\n- z\n  ```\n  c\n  ```\n# h",
            "OOUUPCCCO",
        ),
        ("a\n===\n2. x\n   ```\n   c\n   ```\n\n# h", "OOUUUUUU"),
    ] {
        check(text, labels, "");
    }
}

/// Headings in list items and quotes, and indented code in an item, which
/// is not one.
#[test]
fn headings_in_containers_match_the_reference_model() {
    let _metrics = metrics_guard();
    check(
        "- # a\n> ## b\n1. text\n2. # c\n   # d\n       # deep\ntext",
        "PPPPPUO",
        "hh.hh..",
    );
}
