//! Leaving a grid by keyboard lands on the line next to the table: below,
//! the line after its last row (the delimiter row, for a header-only
//! table); above, the line before its header; never between a CR and its
//! LF, and at the document's edge the caret stays. Up, Down, Left and
//! Right; LF and CRLF; header-only and normal tables; at the document's
//! start and end, with and without a final line break.
use super::support::{Ed, cells, metrics_guard};
use eframe::egui::{Key, Modifiers};

/// A fixture: its text, the header's line and the table's row count.
struct Fixture {
    text: String,
    header: usize,
    rows: usize,
}

impl Fixture {
    fn lines(&self) -> Vec<&str> {
        self.text.split('\n').collect()
    }

    fn line_start(&self, line: usize) -> usize {
        self.lines()[..line]
            .iter()
            .map(|text| text.chars().count() + 1)
            .sum()
    }

    /// Where the content of `line` ends, before its line ending.
    fn content_end(&self, line: usize) -> usize {
        let text = self.lines()[line];
        self.line_start(line) + text.trim_end_matches('\r').chars().count()
    }

    fn last_row(&self) -> usize {
        self.header + self.rows - 1
    }

    /// The line after the table, if there is one.
    fn below(&self) -> Option<usize> {
        let line = self.last_row() + 1;
        (line < self.lines().len()).then_some(line)
    }

    /// The line before the header, if there is one.
    fn above(&self) -> Option<usize> {
        self.header.checked_sub(1)
    }

    fn cells(&self, row: usize) -> Vec<std::ops::Range<usize>> {
        cells(&self.text, self.header + row)
    }

    /// The last row the caret can be in: the header of a header-only table.
    fn last_cell_row(&self) -> usize {
        if self.rows == 2 { 0 } else { self.rows - 1 }
    }
}

fn fixtures() -> Vec<Fixture> {
    let mut out = Vec::new();
    for nl in ["\n", "\r\n"] {
        for body in [false, true] {
            let body_row = if body {
                format!("{nl}| c | d |")
            } else {
                String::new()
            };
            let table = format!("| a | b |{nl}|---|---|{body_row}");
            let rows = if body { 3 } else { 2 };
            for (text, header) in [
                (format!("Intro{nl}{nl}{table}{nl}{nl}After"), 2),
                (format!("{table}{nl}{nl}After"), 0),
                (format!("Intro{nl}{nl}{table}{nl}"), 2),
                (format!("Intro{nl}{nl}{table}"), 2),
            ] {
                out.push(Fixture { text, header, rows });
            }
        }
    }
    out
}

fn grid(fixture: &Fixture) -> Ed {
    let mut ed = Ed::new(&fixture.text, true);
    ed.settle();
    assert!(ed.parts().is_some(), "a grid: {:?}", fixture.text);
    ed
}

/// The caret after pressing `keys` from `from`, one frame each.
fn after(ed: &mut Ed, from: usize, keys: &[Key]) -> usize {
    ed.caret_at(from);
    for key in keys {
        ed.press_with(*key, Modifiers::NONE);
    }
    ed.cursor()
}

#[test]
fn right_from_the_last_cell_goes_to_the_start_of_the_line_below() {
    let _metrics = metrics_guard();
    for fixture in fixtures() {
        let mut ed = grid(&fixture);
        let from = fixture.cells(fixture.last_cell_row())[1].end;
        let expected = fixture
            .below()
            .map_or(from, |line| fixture.line_start(line));
        assert_eq!(
            after(&mut ed, from, &[Key::ArrowRight]),
            expected,
            "{:?}",
            fixture.text
        );
        assert_eq!(ed.text(), fixture.text);
    }
}

#[test]
fn left_from_the_first_cell_goes_to_the_end_of_the_line_above() {
    let _metrics = metrics_guard();
    for fixture in fixtures() {
        let mut ed = grid(&fixture);
        let from = fixture.cells(0)[0].start;
        let expected = fixture
            .above()
            .map_or(from, |line| fixture.content_end(line));
        assert_eq!(
            after(&mut ed, from, &[Key::ArrowLeft]),
            expected,
            "{:?}",
            fixture.text
        );
    }
}

#[test]
fn down_from_the_last_row_and_up_from_the_header_go_to_the_next_line() {
    let _metrics = metrics_guard();
    for fixture in fixtures() {
        let mut ed = grid(&fixture);
        for (key, row, target) in [
            (Key::ArrowDown, fixture.last_cell_row(), fixture.below()),
            (Key::ArrowUp, 0, fixture.above()),
        ] {
            let from = fixture.cells(row)[0].start + 1;
            let caret = after(&mut ed, from, &[key]);
            match target {
                Some(line) => assert!(
                    (fixture.line_start(line)..=fixture.content_end(line)).contains(&caret),
                    "{key:?} {:?}: {caret}",
                    fixture.text
                ),
                None => assert_eq!(caret, from, "{key:?} {:?}", fixture.text),
            }
        }
    }
}

/// A second press continues from the line the first reached: the caret is
/// never drawn back into the table.
#[test]
fn leaving_below_twice_never_returns_to_the_table() {
    let _metrics = metrics_guard();
    for fixture in fixtures() {
        let Some(below) = fixture.below() else {
            continue;
        };
        let mut ed = grid(&fixture);
        let row = fixture.last_cell_row();
        for (from, key) in [
            (fixture.cells(row)[0].start + 1, Key::ArrowDown),
            (fixture.cells(row)[1].end, Key::ArrowRight),
        ] {
            let caret = after(&mut ed, from, &[key, key]);
            assert!(
                caret >= fixture.line_start(below),
                "{key:?} {:?}: {caret}",
                fixture.text
            );
        }
    }
}
