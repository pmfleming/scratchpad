//! What one line means to the table finder, and the reads of the lines it
//! needs beyond the visible slice.
//!
//! A line is judged by its text alone, the same way wherever the text comes
//! from: a line that starts with a pipe is a candidate row, any other is
//! classified as the fence scanner classifies it, from its first
//! [`PROBE_BYTES`] bytes. A line these do not decide is [`Kind::Unknown`],
//! which leaves the tables that depend on it plain source. So whether a
//! table is a grid follows from the document alone, not from how much of it
//! a lookup's slice held.
//!
//! Lines beyond the slice are read in windows of at most [`WINDOW_LINES`]
//! lines and [`WINDOW_CHARS`] chars, each with one range read, and only as
//! far as the finder asks. A line too long to be a row is read as its start.
use super::super::fence_line::{FenceLineScanner, LineClass, Mark, Tail};
use super::Lookup;
use super::grid::MAX_ROW_BYTES;
use super::read::{self, ReadLine};
use crate::app::domain::buffer::{PieceTreeLite, TextPin};
use std::ops::{ControlFlow, Range};

/// Bytes of a line that may decide its class.
pub(super) const PROBE_BYTES: usize = 256;
/// Most lines one window read holds.
const WINDOW_LINES: usize = 128;
/// Most chars one window read holds: a longest row and its line break fit.
const WINDOW_CHARS: usize = MAX_ROW_BYTES + 64;

/// What a line is to the table finder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::domain::markdown) enum Kind {
    /// Starts with a pipe: a table row, or paragraph text.
    Pipe,
    /// A lone pipe: paragraph text, but no row, so it ends a table.
    LonePipe,
    /// Paragraph text, or a row of a table without outer pipes.
    Text,
    /// `===` or `--`: it ends a paragraph as a heading; otherwise text.
    Underline,
    /// Ends a paragraph and a table: a blank line, or the start of a block
    /// that may interrupt a paragraph.
    Boundary,
    /// Continues a paragraph, but ends a table and starts a block of its own
    /// anywhere else: a list item that may not interrupt a paragraph, an
    /// HTML block of kind 7, indented code.
    Weak,
    /// Its text does not say (or was not read).
    Unknown,
}

impl Kind {
    /// `whole`: `text` is all of the line.
    pub(super) fn of(text: &str, whole: bool) -> Self {
        let indent = text.bytes().take(4).take_while(|byte| *byte == b' ');
        let indent = indent.count();
        if indent < 4 && text.as_bytes().get(indent) == Some(&b'|') {
            match is_blank(text, indent + 1, whole) {
                Some(true) => return Self::LonePipe,
                None => return Self::Unknown,
                Some(false) if indent == 0 => return Self::Pipe,
                Some(false) => {}
            }
        }
        class_of(text).map_or(Self::Unknown, |class| Self::of_class(&class))
    }

    pub(super) fn of_class(class: &LineClass) -> Self {
        if class.overflow() || class.lone_cr() {
            return Self::Unknown;
        }
        if class.blank() {
            return Self::Boundary;
        }
        match class.marks().first() {
            Some(mark) => Self::of_mark(mark),
            None if class.tail_col() > 3 => Self::Weak,
            None => Self::of_tail(class),
        }
    }

    /// The kind of a line that starts with the quote or list mark `mark`.
    fn of_mark(mark: &Mark) -> Self {
        let interrupts = !mark.is_item() || mark.interrupts() || mark.may_be_underline();
        if mark.col() <= 3 && interrupts {
            Self::Boundary
        } else {
            Self::Weak
        }
    }

    fn of_tail(class: &LineClass) -> Self {
        match class.tail() {
            Tail::Text if class.underline() => Self::Underline,
            Tail::Text => Self::Text,
            Tail::Html if class.html().is_none_or(|html| html.kind == 7) => Self::Weak,
            Tail::Blank | Tail::Fence | Tail::Heading | Tail::Break | Tail::Html => Self::Boundary,
        }
    }

    /// Ends a table it follows: `None` when that is not known.
    pub(in crate::app::domain::markdown) fn ends_table(self) -> Option<bool> {
        match self {
            Self::Boundary | Self::Weak | Self::LonePipe => Some(true),
            Self::Pipe | Self::Text | Self::Underline => Some(false),
            Self::Unknown => None,
        }
    }
}

/// Whether the line `text` is blank from byte `from` on. Of a line longer
/// than a row only so much counts as is read of it wherever it is: `None`
/// when that does not say.
fn is_blank(text: &str, from: usize, whole: bool) -> Option<bool> {
    let known = whole && text.len() <= MAX_ROW_BYTES;
    let read = if known { text.len() } else { PROBE_BYTES };
    let blank = text.as_bytes()[from..read.min(text.len()).max(from)]
        .iter()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r'));
    (known || !blank).then_some(blank)
}

/// The class of the line `text`, if its first bytes decide it.
fn class_of(text: &str) -> Option<LineClass> {
    let whole = text.len() <= PROBE_BYTES;
    let probe = &text[..text.floor_char_boundary(PROBE_BYTES)];
    let mut scanner = FenceLineScanner::wanting(0);
    let _ = scanner.feed(probe.as_bytes(), |_| ControlFlow::Continue(0));
    if whole {
        Some(scanner.finish_line())
    } else {
        scanner.decided()
    }
}

/// The document's lines as the finder sees them: those of the slice, and
/// those read around it so far.
pub(in crate::app::domain::markdown) struct Lines<'a> {
    lookup: &'a Lookup<'a>,
    /// Lines read above the slice, the nearest first.
    above: Vec<ReadLine>,
    /// Lines read below the slice, in order.
    below: Vec<ReadLine>,
    awaited: Option<&'a mut AwaitedText>,
}

/// Text the disk has not delivered yet: a frame goes on without it.
#[derive(Default)]
pub(in crate::app::domain::markdown) struct AwaitedText {
    pub(in crate::app::domain::markdown) missing: bool,
    /// What is there, kept until the rest is.
    held: TextPin,
}

impl AwaitedText {
    /// Starts another try. Returns what the last one kept in memory, to be
    /// let go of after this one, which keeps what it finds there.
    pub(in crate::app::domain::markdown) fn retry(&mut self) -> TextPin {
        self.missing = false;
        std::mem::take(&mut self.held)
    }

    #[cfg(test)]
    pub(super) fn held_bodies(&self) -> usize {
        self.held.held_bodies()
    }

    /// Whether what is read to find `lines` is in memory.
    pub(super) fn has_lines(&mut self, tree: &PieceTreeLite, lines: Range<usize>) -> bool {
        self.missing = self.missing || !tree.lines_ready(lines, &mut self.held);
        !self.missing
    }

    /// Whether the text of the chars `range` is in memory.
    pub(super) fn has_text(&mut self, tree: &PieceTreeLite, range: Range<usize>) -> bool {
        self.missing = self.missing || !tree.range_ready(range, &mut self.held);
        !self.missing
    }
}

impl<'a> Lines<'a> {
    pub(super) fn new(lookup: &'a Lookup<'a>) -> Self {
        Self {
            lookup,
            above: Vec::new(),
            below: Vec::new(),
            awaited: None,
        }
    }

    /// Lines that are not waited for: one that is not in memory is left out,
    /// as if its read had failed, and `awaited` says so.
    pub(super) fn awaiting(lookup: &'a Lookup<'a>, awaited: &'a mut AwaitedText) -> Self {
        Self {
            awaited: Some(awaited),
            ..Self::new(lookup)
        }
    }

    /// Lines of the document.
    pub(in crate::app::domain::markdown) fn count(&self) -> usize {
        self.lookup.line_count
    }

    /// The text of `line` without its `\n`, read if it is not at hand, and
    /// whether that is all of it: only the start of a line longer than a
    /// window is read. `None` past the document's end, or if a read fails.
    fn text(&mut self, line: usize) -> Option<(&str, bool)> {
        let slice = &self.lookup.slice;
        let (first, end) = (slice.first_line, slice.end_line());
        if line >= self.lookup.line_count {
            return None;
        }
        let read = if line < first {
            let index = first - 1 - line;
            self.read_above(first, index)?;
            self.above.get(index)
        } else if line < end {
            return slice.line(line).map(|text| (text, true));
        } else {
            self.read_below(end, line - end)?;
            self.below.get(line - end)
        };
        read.map(|read| (read.text.as_str(), read.whole))
    }

    /// Reads lines above line `first`, the slice's first, until that at
    /// `index` of [`Self::above`] is there.
    fn read_above(&mut self, first: usize, index: usize) -> Option<()> {
        while self.above.len() <= index {
            let top = first - self.above.len();
            let awaited = self.awaited.as_deref_mut();
            let most = (WINDOW_LINES, WINDOW_CHARS);
            let read = read::lines_above(self.lookup.tree, top, most, awaited)?;
            self.above.extend(read);
        }
        Some(())
    }

    /// Reads lines from line `end`, the first below the slice, until that at
    /// `index` of [`Self::below`] is there.
    fn read_below(&mut self, end: usize, index: usize) -> Option<()> {
        while self.below.len() <= index {
            let from = end + self.below.len();
            let to = from
                .saturating_add(WINDOW_LINES)
                .min(self.lookup.line_count);
            let awaited = self.awaited.as_deref_mut();
            let read = read::lines_below(self.lookup.tree, from..to, WINDOW_CHARS, awaited)?;
            self.below.extend(read);
        }
        Some(())
    }

    /// The text of `line` if it is short enough to be a table's row.
    pub(in crate::app::domain::markdown) fn row(&mut self, line: usize) -> Option<&str> {
        self.text(line)
            .and_then(|(text, whole)| (whole && text.len() <= MAX_ROW_BYTES).then_some(text))
    }

    /// Bytes of `line`; of one longer than a row, what is read to know it.
    pub(in crate::app::domain::markdown) fn bytes(&mut self, line: usize) -> usize {
        self.text(line).map_or(0, |(text, _)| {
            if text.len() > MAX_ROW_BYTES {
                PROBE_BYTES
            } else {
                text.len()
            }
        })
    }

    pub(in crate::app::domain::markdown) fn kind(&mut self, line: usize) -> Kind {
        self.text(line)
            .map_or(Kind::Unknown, |(text, whole)| Kind::of(text, whole))
    }
}
