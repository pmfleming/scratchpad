//! The table finder against an independent GitHub Flavored Markdown parser
//! (comrak, a port of GitHub's cmark-gfm): the specification's examples and
//! generated documents.
//!
//! Scratchpad shows a table as a grid when its rows are strict, so the two
//! are compared on those: every grid must be a table comrak finds, line for
//! line, and every top-level table comrak finds whose rows are strict must
//! be a grid, unless the fence index cannot tell that its lines, and those
//! right above it, are top-level text.
use super::support::{metrics_guard, random_pieces, started};
use crate::app::domain::TextDocument;
use crate::app::domain::markdown::{FenceState, GridTable, SliceLines};
use comrak::nodes::NodeValue;
use comrak::{Arena, Options, parse_document};
use rand::{SeedableRng, rngs::StdRng};
use std::ops::Range;

/// Lines of the top-level tables comrak finds in `text`.
fn gfm_tables(text: &str) -> Vec<Range<usize>> {
    let arena = Arena::new();
    let mut options = Options::default();
    options.extension.table = true;
    let root = parse_document(&arena, text, &options);
    root.children()
        .filter_map(|node| {
            let node = node.data.borrow();
            matches!(node.value, NodeValue::Table(_))
                .then(|| node.sourcepos.start.line - 1..node.sourcepos.end.line)
        })
        .collect()
}

/// What Scratchpad finds in `text`: its grids, and the fence states.
fn found(text: &str) -> (Vec<Range<usize>>, Vec<FenceState>) {
    let mut document = TextDocument::new(text.to_owned());
    let mut fences = started(&mut document);
    let count = text.split('\n').count();
    let slice = SliceLines {
        text,
        first_line: 0,
    };
    let grids = fences.grid_tables(document.piece_tree(), slice);
    let grids = grids.iter().map(|table| table.lines()).collect();
    (grids, fences.index().states(0..count).collect())
}

/// Compares the two on `text`; the number of grids.
fn compare(text: &str) -> usize {
    let tables = gfm_tables(text);
    let (grids, states) = found(text);
    for grid in &grids {
        assert!(
            tables.contains(grid),
            "grid {grid:?}, but GitHub has {tables:?} in\n{text}"
        );
    }
    let lines: Vec<&str> = text.split('\n').collect();
    for table in tables {
        let strict = GridTable::from_lines(table.start, &lines[table.clone()], true).is_some();
        // The lines above it, up to a blank one, are read as top-level text.
        let above = lines[..table.start]
            .iter()
            .rposition(|line| line.trim().is_empty())
            .map_or(0, |blank| blank + 1);
        let known = states[above..table.end]
            .iter()
            .all(|state| *state == FenceState::Outside);
        assert!(
            !(strict && known) || grids.contains(&table),
            "GitHub's table {table:?} is no grid ({grids:?}) in\n{text}"
        );
    }
    grids.len()
}

/// A pipe after two backslashes is escaped, as GitHub renders it; comrak
/// counts the backslashes, so it is not asked.
#[test]
fn a_pipe_after_any_backslash_is_escaped() {
    let _metrics = metrics_guard();
    assert_eq!(found("| a \\\\| b |\n|---|\n| 1 |\n").0, vec![0..3]);
    assert!(found("| a \\\\| b |\n|---|---|\n| 1 | 2 |\n").0.is_empty());
}

#[test]
fn the_specification_s_table_examples() {
    let _metrics = metrics_guard();
    let examples = [
        ("| foo | bar |\n| --- | --- |\n| baz | bim |\n", 1),
        ("| abc | defghi |\n:-: | -----------:\nbar | baz\n", 0),
        (
            "| f\\|oo  |\n| ------ |\n| b `\\|` az |\n| b **\\|** im |\n",
            1,
        ),
        ("| abc | def |\n| --- | --- |\n| bar | baz |\n> bar\n", 1),
        (
            "| abc | def |\n| --- | --- |\n| bar | baz |\nbar\n\nbar\n",
            0,
        ),
        ("| abc | def |\n| --- |\n| bar |\n", 0),
        (
            "| abc | def |\n| --- | --- |\n| bar |\n| bar | baz | boo |\n",
            0,
        ),
        ("| abc | def |\n| --- | --- |\n", 1),
    ];
    for (text, grids) in examples {
        assert_eq!(compare(text), grids, "{text}");
    }
}

/// A tag that starts an HTML block only outside a paragraph never comes right
/// after a quote or a list item: GitHub reads it as a block there, the
/// CommonMark reference (which the fence machine follows) as their text. Nor does an
/// underline come after nothing but link definitions, which it does not make a
/// heading: the finder takes them for text. Nor is a blank line indented as
/// far as an empty list item's content, which GitHub has continue the item.
const PIECES: &[&str] = &[
    "| a | b |\n|---|---|\n",
    "| a | b |\n|---|---|\n| 1 | 2 |\n",
    "| a |\n|---|\n",
    "\n| a | b |\n|---|---|\n",
    "| a | b |\n",
    "| a | b |\n",
    "| c | d |\n",
    "|---|---|\n",
    "|---|---|\n",
    "|:-:|--:|\n",
    "| a |\n",
    "|---|\n",
    "|:--|\n",
    "| 1 | 2 | 3 |\n",
    "| a \\| b | c |\n",
    "a | b\n",
    "--- | ---\n",
    ":-\n",
    ":-:|:-:\n",
    "- | -\n",
    "text\n",
    "text\n",
    "\n",
    "\n",
    "\n",
    " \n",
    "===\n",
    "---\n",
    "--\n",
    "-\n",
    "***\n",
    "# heading\n",
    "  ## heading\n",
    "#no heading\n",
    "```\n",
    "~~~ x\n",
    "    code\n",
    "\tcode\n",
    "    |---|---|\n",
    "- item\n",
    "* \n",
    "1. item\n",
    "2. item\n",
    "2. a | b\n",
    "> quote\n",
    ">\n",
    "    > text\n",
    "<div>\n",
    "</div>\n",
    "\n\n<x-y>\n",
    "\n# heading\ntext\n<x-y>\n",
    "<!-- x -->\n",
    "<!-- x\n",
    "-->\n",
    "[a]: /u\ntext\n",
    "  | a | b |\n",
    "| a | b |  \n",
    "|\n",
    " |\n",
    "  | \n",
    "||\n",
    "| a |",
    " b |\n",
];

/// Compares the two on `count` documents of up to 12 pieces from `seed` on.
fn compare_generated(seed: u64, count: u64) -> usize {
    (seed..seed + count)
        .map(|seed| {
            let mut rng = StdRng::seed_from_u64(seed);
            let text = random_pieces(&mut rng, PIECES, 2 + usize::try_from(seed % 11).unwrap());
            compare(&text)
        })
        .sum()
}

#[test]
fn generated_documents_have_the_tables_github_finds() {
    let _metrics = metrics_guard();
    let grids = compare_generated(0, 20_000);
    assert!(grids > 500, "{grids} grids compared");
}

/// The same over many more documents: run by hand after a change to the
/// finder or the fence machine.
#[test]
#[ignore = "takes about a minute"]
fn many_generated_documents_have_the_tables_github_finds() {
    let _metrics = metrics_guard();
    std::thread::scope(|scope| {
        for thread in 1..=8 {
            scope.spawn(move || compare_generated(thread << 32, 100_000));
        }
    });
}
