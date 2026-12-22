//! The classification of one line, as the scanner leaves it for the machine.
use super::super::{FenceChar, FenceMarker};
use super::MAX_MARKS;

/// A container marker: a block quote's `>` or a list item's marker. One
/// word (column, content column, flags), written and read whole.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Mark(u32);

impl Mark {
    pub(super) const ITEM: u8 = 1;
    pub(super) const INTERRUPTS: u8 = 2;
    pub(super) const EMPTY: u8 = 4;
    pub(super) const SETEXT: u8 = 8;

    pub(super) fn new(col: u8, content: u8, flags: u8) -> Self {
        Self(u32::from(col) | u32::from(content) << 8 | u32::from(flags) << 16)
    }

    /// Column of the marker.
    #[must_use]
    pub(crate) fn col(self) -> u8 {
        self.0 as u8
    }

    /// Column where the container's content starts.
    #[must_use]
    pub(crate) fn content(self) -> u8 {
        (self.0 >> 8) as u8
    }

    pub(super) fn flags(self) -> u8 {
        (self.0 >> 16) as u8
    }

    /// A list item, not a block quote.
    #[must_use]
    pub(crate) fn is_item(self) -> bool {
        self.flags() & Self::ITEM != 0
    }

    /// An item that may interrupt a paragraph: a bullet, or the number 1,
    /// with content on the line.
    #[must_use]
    pub(crate) fn interrupts(self) -> bool {
        self.flags() & Self::INTERRUPTS != 0
    }

    /// An item with nothing after its marker.
    #[must_use]
    pub(crate) fn is_empty(self) -> bool {
        self.flags() & Self::EMPTY != 0
    }

    /// A lone `-`: it may be a setext underline instead.
    #[must_use]
    pub(crate) fn may_be_underline(self) -> bool {
        self.flags() & Self::SETEXT != 0
    }
}

/// What follows a line's container markers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tail {
    /// Nothing but spaces and tabs.
    #[default]
    Blank,
    Text,
    /// A run of at least three backticks or tildes; see [`LineClass::fence`].
    Fence,
    /// An ATX heading.
    Heading,
    /// A thematic break (`***`, `- - -`, `___`).
    Break,
    /// The start of an HTML block; see [`LineClass::html`].
    Html,
}

/// The start of an HTML block: its CommonMark kind (1 to 7) and, for kinds
/// 1 to 5, whether its end condition holds on the same line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HtmlStart {
    pub(crate) kind: u8,
    pub(crate) closed: bool,
}

/// What one line can be, as far as Markdown's block structure goes.
///
/// Its fields besides the markers are bits of one word, read and written
/// whole: the scanner sets them byte by byte as it reads, and the machine
/// reads several at once, which would otherwise wait on each of those
/// writes.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LineClass {
    pub(super) marks: [Mark; MAX_MARKS],
    pub(super) bits: u64,
    pub(super) fence_len: u32,
}

// `LineClass::bits`: offset and width of each field.
pub(super) const MARK_COUNT: (u32, u32) = (0, 3);
pub(super) const OVERFLOW: (u32, u32) = (3, 1);
pub(super) const TAIL: (u32, u32) = (4, 3);
pub(super) const TAIL_COL: (u32, u32) = (8, 8);
pub(super) const INDENT: (u32, u32) = (16, 8);
pub(super) const BLANK: (u32, u32) = (24, 1);
pub(super) const LONE_CR: (u32, u32) = (25, 1);
pub(super) const UNDERLINE: (u32, u32) = (26, 1);
pub(super) const DELIMITER_ROW: (u32, u32) = (27, 1);
/// 0: none, 1: backticks, 2: tildes.
pub(super) const FENCE_CHAR: (u32, u32) = (28, 2);
pub(super) const FENCE_CAN_CLOSE: (u32, u32) = (30, 1);
pub(super) const HTML_KIND: (u32, u32) = (32, 3);
pub(super) const HTML_CLOSED: (u32, u32) = (35, 1);
pub(super) const ENDS: (u32, u32) = (40, 8);

impl LineClass {
    pub(super) fn get(&self, (offset, width): (u32, u32)) -> u8 {
        ((self.bits >> offset) & ((1 << width) - 1)) as u8
    }

    pub(super) fn set(&mut self, (offset, width): (u32, u32), value: u8) {
        let mask = ((1u64 << width) - 1) << offset;
        self.bits = (self.bits & !mask) | ((u64::from(value) << offset) & mask);
    }

    pub(super) fn flag(&self, field: (u32, u32)) -> bool {
        self.get(field) != 0
    }

    pub(super) fn set_tail(&mut self, tail: Tail, col: u8) {
        self.set(TAIL, tail as u8);
        self.set(TAIL_COL, col);
    }

    /// The container markers, in order.
    #[must_use]
    pub(crate) fn marks(&self) -> &[Mark] {
        &self.marks[..usize::from(self.get(MARK_COUNT))]
    }

    pub(super) fn mark_count(&self) -> u8 {
        self.get(MARK_COUNT)
    }

    /// More markers than [`MAX_MARKS`]: the line's structure is not known.
    #[must_use]
    pub(crate) fn overflow(&self) -> bool {
        self.flag(OVERFLOW)
    }

    #[must_use]
    pub(crate) fn tail(&self) -> Tail {
        match self.get(TAIL) {
            0 => Tail::Blank,
            1 => Tail::Text,
            2 => Tail::Fence,
            3 => Tail::Heading,
            4 => Tail::Break,
            _ => Tail::Html,
        }
    }

    /// Column where the tail starts.
    #[must_use]
    pub(crate) fn tail_col(&self) -> u8 {
        self.get(TAIL_COL)
    }

    /// Columns of leading whitespace, saturating.
    #[must_use]
    pub(crate) fn indent(&self) -> u8 {
        self.get(INDENT)
    }

    /// Nothing but whitespace: no marker, a blank tail.
    #[must_use]
    pub(crate) fn blank(&self) -> bool {
        self.flag(BLANK)
    }

    /// A carriage return followed by anything but the line feed.
    #[must_use]
    pub(crate) fn lone_cr(&self) -> bool {
        self.flag(LONE_CR)
    }

    /// The text is a run of `=` or of `-` with only blanks after it.
    #[must_use]
    pub(crate) fn underline(&self) -> bool {
        self.flag(UNDERLINE)
    }

    /// The text could be a table's delimiter row: only `|`, `:`, `-` and
    /// blanks, with a `-` and a `|` or `:`.
    #[must_use]
    pub(crate) fn delimiter_row(&self) -> bool {
        self.flag(DELIMITER_ROW)
    }

    /// The tail's fence run, if the tail is one.
    #[must_use]
    pub(crate) fn fence(&self) -> Option<FenceMarker> {
        if self.tail() != Tail::Fence {
            return None;
        }
        let marker = match self.get(FENCE_CHAR) {
            1 => FenceChar::Backtick,
            2 => FenceChar::Tilde,
            _ => return None,
        };
        Some(FenceMarker {
            marker,
            length: self.fence_len as usize,
            can_close: self.flag(FENCE_CAN_CLOSE),
        })
    }

    /// The tail's HTML start, if the tail is one.
    #[must_use]
    pub(crate) fn html(&self) -> Option<HtmlStart> {
        (self.tail() == Tail::Html).then(|| HtmlStart {
            kind: self.get(HTML_KIND),
            closed: self.flag(HTML_CLOSED),
        })
    }

    /// Whether the line ends a raw HTML block of `kind` (1 to 5). Known only
    /// for the kinds the scanner was asked about.
    #[must_use]
    pub(crate) fn ends_html(&self, kind: u8) -> bool {
        self.get(ENDS) & (1 << kind) != 0
    }

    /// The line as a code fence line at the top level: no marker, at most
    /// three columns of indentation.
    #[must_use]
    pub(crate) fn top_level_fence(&self) -> Option<FenceMarker> {
        self.fence()
            .filter(|_| self.mark_count() == 0 && self.tail_col() <= 3)
    }

    /// Plain text or a blank line at the top level: no marker, no block
    /// start, less than four columns in, nothing that could underline or
    /// end anything, no lone CR. Outside every block it changes nothing but
    /// whether a paragraph is open.
    #[must_use]
    pub(crate) fn is_plain(&self) -> bool {
        const NOT_PLAIN: u64 = field_mask(MARK_COUNT)
            | field_mask(OVERFLOW)
            | field_mask(LONE_CR)
            | field_mask(UNDERLINE)
            | field_mask(DELIMITER_ROW);
        self.bits & NOT_PLAIN == 0
            && match self.tail() {
                Tail::Blank => true,
                Tail::Text => self.tail_col() < 4,
                _ => false,
            }
    }
}

const fn field_mask((offset, width): (u32, u32)) -> u64 {
    ((1u64 << width) - 1) << offset
}

impl std::fmt::Debug for LineClass {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LineClass")
            .field("marks", &self.marks())
            .field("overflow", &self.overflow())
            .field("tail", &self.tail())
            .field("tail_col", &self.tail_col())
            .field("indent", &self.indent())
            .field("blank", &self.blank())
            .field("lone_cr", &self.lone_cr())
            .field("fence", &self.fence())
            .field("html", &self.html())
            .field("underline", &self.underline())
            .field("delimiter_row", &self.delimiter_row())
            .field("ends", &self.get(ENDS))
            .finish()
    }
}
