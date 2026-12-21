//! Streaming line classification over text that arrives in pieces, for the
//! fence state machine (`fence_machine`).
//!
//! The scanner keeps O(1) state per line, so a line split across pieces, or a
//! line of any length, costs no buffering. It reads what CommonMark's block
//! structure needs of a line, on its own, without the lines around it:
//!
//! - up to [`MAX_MARKS`] container markers: a block quote's `>`, or a list
//!   item's bullet or number with the column its content starts at;
//! - what follows them (the tail): nothing, a fence run, an ATX heading, a
//!   thematic break, the start of an HTML block (CommonMark's kinds 1 to 7),
//!   or text, with whether that text could be a setext underline or a table's
//!   delimiter row;
//! - whether the line ends the raw HTML blocks the caller asks about.
//!
//! Most lines are decided by their first bytes; the rest is skipped with
//! `memchr`, which also finds a carriage return that does not end the line
//! (a lone CR): Markdown breaks the line there, the editor does not. A line
//! whose end matters (a thematic break, an underline, a delimiter row, a
//! complete HTML tag, an HTML end marker) is read to its end, byte by byte,
//! only while that is still possible.
//!
//! Columns count tabs to the next multiple of four, as CommonMark does; they
//! saturate at 255. Markers are not looked for past column
//! [`MAX_MARKER_COLUMN`]: that far right, every container the machine tracks
//! has its content at least four columns to the left, so the line is
//! indented code or continuation text whatever it holds.
use super::{FenceChar, FenceMarker};
use std::ops::ControlFlow;

/// Container markers one line can hold; more make the line `overflow`.
pub(crate) const MAX_MARKS: usize = 4;
/// Markers start at most this many columns in.
const MAX_MARKER_COLUMN: u16 = 100;

/// A container marker: a block quote's `>` or a list item's marker. One
/// word (column, content column, flags), written and read whole.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Mark(u32);

impl Mark {
    const ITEM: u8 = 1;
    const INTERRUPTS: u8 = 2;
    const EMPTY: u8 = 4;
    const SETEXT: u8 = 8;

    fn new(col: u8, content: u8, flags: u8) -> Self {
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

    fn flags(self) -> u8 {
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
    marks: [Mark; MAX_MARKS],
    bits: u64,
    fence_len: u32,
}

// `LineClass::bits`: offset and width of each field.
const MARK_COUNT: (u32, u32) = (0, 3);
const OVERFLOW: (u32, u32) = (3, 1);
const TAIL: (u32, u32) = (4, 3);
const TAIL_COL: (u32, u32) = (8, 8);
const INDENT: (u32, u32) = (16, 8);
const BLANK: (u32, u32) = (24, 1);
const LONE_CR: (u32, u32) = (25, 1);
const UNDERLINE: (u32, u32) = (26, 1);
const DELIMITER_ROW: (u32, u32) = (27, 1);
/// 0: none, 1: backticks, 2: tildes.
const FENCE_CHAR: (u32, u32) = (28, 2);
const FENCE_CAN_CLOSE: (u32, u32) = (30, 1);
const HTML_KIND: (u32, u32) = (32, 3);
const HTML_CLOSED: (u32, u32) = (35, 1);
const ENDS: (u32, u32) = (40, 8);

impl LineClass {
    fn get(&self, (offset, width): (u32, u32)) -> u8 {
        ((self.bits >> offset) & ((1 << width) - 1)) as u8
    }

    fn set(&mut self, (offset, width): (u32, u32), value: u8) {
        let mask = ((1u64 << width) - 1) << offset;
        self.bits = (self.bits & !mask) | ((u64::from(value) << offset) & mask);
    }

    fn flag(&self, field: (u32, u32)) -> bool {
        self.get(field) != 0
    }

    fn set_tail(&mut self, tail: Tail, col: u8) {
        self.set(TAIL, tail as u8);
        self.set(TAIL_COL, col);
    }

    /// The container markers, in order.
    #[must_use]
    pub(crate) fn marks(&self) -> &[Mark] {
        &self.marks[..usize::from(self.get(MARK_COUNT))]
    }

    fn mark_count(&self) -> u8 {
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

/// HTML end markers to look for, as a mask of kinds (bit `kind`, 1 to 5).
pub(crate) const ALL_HTML_ENDS: u8 = 0b11_1110;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    /// Whitespace before a token (the first one, or one after a marker).
    #[default]
    Space,
    /// Right after `>`: whether a space follows decides the content column.
    QuoteSpace,
    /// After `-`, `*` or `+`: a list item needs a blank or the line end.
    Bullet,
    /// In the digits of an ordered list marker.
    Ordinal,
    /// After an ordered marker's `.` or `)`.
    Delimiter,
    /// In a run of backticks or tildes.
    Run,
    /// After a fence run of at least three: its info string.
    Info,
    /// In a run of `#`.
    Hashes,
    /// Right after `<`.
    Angle,
    /// After `<!`.
    Bang,
    /// After `<!-`.
    BangDash,
    /// Matching `<![CDATA[`; `tag_len` bytes matched after `<![`.
    Cdata,
    /// Right after `</`.
    CloseSlash,
    /// In a tag name.
    TagName,
    /// Matching a complete open or close tag (HTML kind 7).
    Tag(TagState),
    /// Text: only the whole-line candidates (underline, delimiter row,
    /// thematic break) and end markers are still read.
    Text,
    /// Nothing more to learn; skip to the end of the line.
    Skip,
}

/// Where a complete tag stands, after its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TagState {
    /// Between attributes; `spaced`: a blank came after the last one.
    Between {
        spaced: bool,
    },
    AttrName,
    /// Blanks after an attribute name.
    AfterAttrName,
    BeforeValue,
    Unquoted,
    Quoted(u8),
    /// Right after a quoted value.
    AfterQuoted,
    /// `/` before the final `>`.
    Slash,
    /// After the closing `>`: only blanks may follow.
    Done,
    /// A close tag's name was read: blanks, then `>`.
    Close,
}

/// A thematic break that may run to the end of the line from a token.
#[derive(Clone, Copy, Debug, Default)]
struct BreakRun {
    /// The marker count and column where it started.
    marks: u8,
    col: u16,
    byte: u8,
    count: u8,
    alive: bool,
}

/// Classifies lines fed as byte pieces. Line breaks are `\n` only, as in the
/// piece tree's line index; a `\r` right before it belongs to the break.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FenceLineScanner {
    phase: Phase,
    col: u16,
    class: LineClass,
    /// Column of the token being read.
    token: u16,
    /// A list marker: where it ends, and what kind it is.
    marker_end: u16,
    marker_byte: u8,
    digits: u8,
    zeros_only: bool,
    value_one: bool,
    // A fence run.
    run: usize,
    // A heading's `#` run.
    hashes: u8,
    // An HTML start: the tag name read so far, lowercased.
    tag: [u8; 10],
    tag_len: u8,
    closing: bool,
    /// A block tag's name ended at `/`: only `/>` makes it a block start.
    block_tag_slash: bool,
    /// The HTML kind whose same-line end is being looked for, and the bytes
    /// read since its `<`.
    closing_kind: u8,
    since_angle: u32,
    // Whole-line candidates.
    brk: BreakRun,
    /// `=` or `-` while the text may still be an underline; 0 when not.
    underline: u8,
    underline_blanks: bool,
    delimiter: bool,
    delimiter_dash: bool,
    delimiter_bar: bool,
    // End markers: the last bytes of the line, lowercased, and how many.
    recent: [u8; 11],
    seen: u32,
    /// The kinds whose end markers the caller wants (kept across lines).
    wanted: u8,
    pending_cr: bool,
    /// The line so far was blanks, then plain text from its first token:
    /// the only fields it changed are the phase, the column and the class.
    simple: bool,
    /// Bytes are kept for end markers: some are wanted, or an HTML start
    /// was read.
    remembering: bool,
}

impl FenceLineScanner {
    /// A scanner that also looks for the end markers of the raw HTML block
    /// kinds in `wanted` (see [`ALL_HTML_ENDS`]) on every line.
    #[must_use]
    pub(crate) fn wanting(wanted: u8) -> Self {
        Self {
            wanted,
            remembering: wanted != 0,
            simple: true,
            ..Self::default()
        }
    }

    /// Feeds `bytes`. For every `\n`, `on_line` receives the classification of
    /// the line it ends and answers which HTML end markers to look for on the
    /// next line (a mask, see [`ALL_HTML_ENDS`]); `Break` stops feeding at
    /// once (the rest of `bytes` is ignored and the scanner state is then
    /// unspecified). Bytes after the last `\n` stay pending as the start of
    /// the next line.
    pub(crate) fn feed(
        &mut self,
        bytes: &[u8],
        mut on_line: impl FnMut(&LineClass) -> ControlFlow<(), u8>,
    ) -> ControlFlow<()> {
        // Text without carriage returns (LF files) looks for line feeds only.
        // A CR the previous piece ended with is decided by this one.
        let has_cr = self.pending_cr || memchr::memchr(b'\r', bytes).is_some();
        let mut index = 0;
        while let Some(&byte) = bytes.get(index) {
            if has_cr && self.pending_cr {
                self.pending_cr = false;
                if byte != b'\n' {
                    self.class.set(LONE_CR, 1);
                }
            }
            let Some((step, end)) = self.advance(byte, bytes, index, has_cr) else {
                return ControlFlow::Continue(());
            };
            index += step;
            match end {
                b'\n' => {
                    // The class is lent where it was built: copying it whole right
                    // after its last fields were written would stall on them.
                    self.end_line();
                    let flow = on_line(&self.class);
                    self.reset_line();
                    match flow {
                        ControlFlow::Continue(wanted) => {
                            self.wanted = wanted;
                            self.remembering = wanted != 0;
                        }
                        ControlFlow::Break(()) => return ControlFlow::Break(()),
                    }
                }
                b'\r' => self.pending_cr = true,
                _ => {}
            }
        }
        ControlFlow::Continue(())
    }

    /// One step from `bytes[index]` (`byte`): while skipping, to just past
    /// the next line break (`None` when the bytes hold none); else over
    /// `byte`, pushed unless it is a break. The step's length and last byte.
    #[inline(always)]
    fn advance(
        &mut self,
        byte: u8,
        bytes: &[u8],
        index: usize,
        has_cr: bool,
    ) -> Option<(usize, u8)> {
        if self.phase == Phase::Skip && !self.watching() {
            let rest = bytes.get(index..).unwrap_or_default();
            let offset = if has_cr {
                memchr::memchr2(b'\n', b'\r', rest)
            } else {
                memchr::memchr(b'\n', rest)
            }?;
            return Some((offset + 1, rest.get(offset).copied().unwrap_or(b'\r')));
        }
        if !matches!(byte, b'\n' | b'\r') {
            self.push(byte);
        }
        Some((1, byte))
    }

    /// The class of the pending line, if what was read of it decides it:
    /// the rest of the line would only be skipped (a lone CR in it aside).
    #[must_use]
    pub(crate) fn decided(&self) -> Option<LineClass> {
        (self.phase == Phase::Skip && !self.watching()).then(|| {
            let mut ended = *self;
            ended.end_line();
            ended.class
        })
    }

    /// Whether end markers are being looked for, so no byte may be skipped.
    fn watching(&self) -> bool {
        self.wanted != 0 || self.closing_kind != 0
    }

    /// Ends the pending line (end of text, or a `\n` seen by the caller) and
    /// returns its classification. The scanner is ready for the next line,
    /// looking for the same end markers. A `\r` that ends the text ends the
    /// line.
    pub(crate) fn finish_line(&mut self) -> LineClass {
        self.end_line();
        let class = self.class;
        self.reset_line();
        class
    }

    /// Readies the scanner for the next line, looking for the same end
    /// markers. Only what a line reads before it writes is reset: the
    /// buffers of HTML starts and end markers are read only as far as the
    /// line has filled them.
    fn reset_line(&mut self) {
        self.phase = Phase::Space;
        self.col = 0;
        self.class = LineClass::default();
        self.seen = 0;
        if self.simple {
            // A line of plain text from its first token wrote nothing else.
            return;
        }
        self.simple = true;
        self.closing = false;
        self.block_tag_slash = false;
        self.closing_kind = 0;
        self.brk.alive = false;
        self.underline = 0;
        self.underline_blanks = false;
        self.delimiter = false;
        self.delimiter_dash = false;
        self.delimiter_bar = false;
        self.seen = 0;
        self.remembering = self.wanted != 0;
        self.pending_cr = false;
    }

    fn push(&mut self, byte: u8) {
        if self.remembering {
            self.remember(byte);
        }
        if self.brk.alive {
            self.feed_break(byte);
        }
        match self.phase {
            Phase::Space => self.push_space(byte),
            Phase::QuoteSpace => self.push_quote_space(byte),
            Phase::Bullet => self.push_bullet(byte),
            Phase::Ordinal => self.push_ordinal(byte),
            Phase::Delimiter => self.push_delimiter(byte),
            Phase::Run => self.push_run(byte),
            Phase::Info => self.push_info(byte),
            Phase::Hashes => self.push_hashes(byte),
            Phase::Angle => self.push_angle(byte),
            Phase::Bang => self.push_bang(byte),
            Phase::BangDash => self.push_bang_dash(byte),
            Phase::Cdata => self.push_cdata(byte),
            Phase::CloseSlash => self.push_close_slash(byte),
            Phase::TagName => self.push_tag_name(byte),
            Phase::Tag(state) => self.push_tag(state, byte),
            Phase::Text => self.push_text(byte),
            Phase::Skip => {}
        }
    }

    /// Keeps the last bytes of the line for end markers, and checks them at
    /// each `>`.
    fn remember(&mut self, byte: u8) {
        self.recent.copy_within(1.., 0);
        self.recent[self.recent.len() - 1] = byte.to_ascii_lowercase();
        self.seen = self.seen.saturating_add(1);
        self.since_angle = self.since_angle.saturating_add(1);
        if byte != b'>' {
            return;
        }
        if self.wanted != 0 {
            let ends = self.class.get(ENDS) | (ends_here(&self.recent, self.seen) & self.wanted);
            self.class.set(ENDS, ends);
        }
        if self.closing_kind != 0
            && ends_here(&self.recent, self.since_angle) & (1 << self.closing_kind) != 0
        {
            self.closing_kind = 0;
            self.class.set(HTML_CLOSED, 1);
        }
    }

    // Tokens.

    fn advance_column(&mut self, byte: u8) {
        self.col = match byte {
            b'\t' => self.col.saturating_add(4 - self.col % 4),
            _ => self.col.saturating_add(1),
        };
    }

    #[inline]
    fn push_space(&mut self, byte: u8) {
        if matches!(byte, b' ' | b'\t') {
            self.advance_column(byte);
            return;
        }
        self.token_start(byte);
    }

    /// The first byte of a token, at column `col`.
    #[inline]
    fn token_start(&mut self, byte: u8) {
        if !is_token_byte(byte) {
            // Most lines: text from this byte on, which nothing after it can
            // change (no marker, block start, underline, delimiter row or
            // thematic break begins with it).
            let col = sat(self.col);
            if self.class.mark_count() == 0 {
                self.class.set(INDENT, col);
            }
            self.class.set_tail(Tail::Text, col);
            self.brk.alive = false;
            self.phase = Phase::Skip;
            return;
        }
        self.simple = false;
        if self.class.mark_count() == 0 {
            self.class.set(INDENT, sat(self.col));
        }
        self.token = self.col;
        if !self.brk.alive && matches!(byte, b'-' | b'*' | b'_') {
            self.brk = BreakRun {
                marks: self.class.mark_count(),
                col: self.col,
                alive: true,
                ..BreakRun::default()
            };
            self.feed_break(byte);
        }
        if self.col > MAX_MARKER_COLUMN {
            self.text(false);
            return;
        }
        self.advance_column(byte);
        self.phase = match byte {
            b'>' => Phase::QuoteSpace,
            b'-' | b'*' | b'+' => {
                self.marker_byte = byte;
                self.marker_end = self.col;
                Phase::Bullet
            }
            b'0'..=b'9' => {
                self.digits = 1;
                self.zeros_only = byte == b'0';
                self.value_one = byte == b'1';
                Phase::Ordinal
            }
            b'`' | b'~' => {
                self.marker_byte = byte;
                self.run = 1;
                Phase::Run
            }
            b'#' => {
                self.hashes = 1;
                Phase::Hashes
            }
            b'<' => {
                self.since_angle = 1;
                self.remembering = true;
                Phase::Angle
            }
            b'=' => {
                self.start_text(b'=', false);
                return;
            }
            b'|' | b':' => {
                self.start_text(0, true);
                self.delimiter_bar = true;
                return;
            }
            _ => {
                self.text(false);
                return;
            }
        };
    }

    /// The token is text whose first byte was read: `underline` the byte of
    /// a possible underline run, `delimiter` whether it may be a delimiter
    /// row.
    fn start_text(&mut self, underline: u8, delimiter: bool) {
        self.class.set_tail(Tail::Text, sat(self.token));
        self.underline = underline;
        self.delimiter = delimiter;
        self.phase = Phase::Text;
        self.settle_text();
    }

    /// The token is text with no candidate of its own. `overflow`: it is
    /// the rest of a line with too many markers.
    fn text(&mut self, overflow: bool) {
        if overflow {
            self.class.set(OVERFLOW, 1);
        }
        self.start_text(0, false);
    }

    fn push_text(&mut self, byte: u8) {
        if self.underline != 0 {
            match byte {
                b' ' | b'\t' => self.underline_blanks = true,
                _ if byte == self.underline && !self.underline_blanks => {}
                _ => self.underline = 0,
            }
        }
        if self.delimiter {
            match byte {
                b'-' => self.delimiter_dash = true,
                b'|' | b':' => self.delimiter_bar = true,
                b' ' | b'\t' => {}
                _ => self.delimiter = false,
            }
        }
        self.settle_text();
    }

    /// Text with no candidate left is skipped to its end.
    fn settle_text(&mut self) {
        if self.underline == 0 && !self.delimiter && !self.brk.alive {
            self.phase = Phase::Skip;
        }
    }

    fn push_quote_space(&mut self, byte: u8) {
        self.quote_mark(matches!(byte, b' ' | b'\t'));
        if self.phase != Phase::Skip && self.phase != Phase::Text {
            self.phase = Phase::Space;
            self.push_space(byte);
        }
    }

    /// The block quote marker read at `token`; `spaced`: a blank follows it,
    /// the first column of which belongs to the marker.
    fn quote_mark(&mut self, spaced: bool) {
        let content = self.token.saturating_add(1 + u16::from(spaced));
        self.push_mark(Mark::new(sat(self.token), sat(content), 0));
    }

    /// Adds a marker, or ends the markers when there is no room.
    fn push_mark(&mut self, mark: Mark) {
        let count = usize::from(self.class.mark_count());
        if count == MAX_MARKS {
            self.text(true);
            return;
        }
        self.class.marks[count] = mark;
        self.class.set(MARK_COUNT, self.class.mark_count() + 1);
    }

    fn push_bullet(&mut self, byte: u8) {
        if matches!(byte, b' ' | b'\t') {
            self.phase = Phase::Delimiter;
            self.push_delimiter(byte);
            return;
        }
        // `-x`, `**`, `+1`: text. A run of `-` may underline a heading, and
        // `-` may begin a delimiter row.
        let dash = self.marker_byte == b'-';
        self.start_text(if dash { b'-' } else { 0 }, dash);
        if dash {
            self.delimiter_dash = true;
        }
        self.push_text(byte);
    }

    fn push_ordinal(&mut self, byte: u8) {
        match byte {
            b'0'..=b'9' if self.digits < 9 => {
                self.digits += 1;
                self.value_one = self.zeros_only && byte == b'1';
                self.zeros_only &= byte == b'0';
                self.advance_column(byte);
            }
            b'.' | b')' => {
                self.marker_byte = byte;
                self.advance_column(byte);
                self.marker_end = self.col;
                self.phase = Phase::Delimiter;
            }
            _ => {
                self.text(false);
            }
        }
    }

    /// After a marker: blanks, then the content. Every byte of the blanks
    /// lands here; the first other byte decides the item.
    fn push_delimiter(&mut self, byte: u8) {
        if matches!(byte, b' ' | b'\t') {
            self.advance_column(byte);
            return;
        }
        if self.col == self.marker_end {
            // `1.x`: no blank after the marker.
            self.text(false);
            return;
        }
        let spaces = self.col - self.marker_end;
        let interrupts = self.bullet() || self.value_one;
        let mut flags = Mark::ITEM;
        if interrupts {
            flags |= Mark::INTERRUPTS;
        }
        let content = if spaces >= 5 {
            self.marker_end.saturating_add(1)
        } else {
            self.col
        };
        self.push_mark(Mark::new(sat(self.token), sat(content), flags));
        if matches!(self.phase, Phase::Text | Phase::Skip) {
            // No room for the marker: the line overflowed.
        } else if spaces >= 5 {
            // Indented code after the marker.
            self.token = self.col;
            self.text(false);
        } else {
            self.phase = Phase::Space;
            self.token_start(byte);
        }
    }

    fn bullet(&self) -> bool {
        matches!(self.marker_byte, b'-' | b'*' | b'+')
    }

    fn push_run(&mut self, byte: u8) {
        if byte == self.marker_byte {
            self.run = self.run.saturating_add(1);
            return;
        }
        if self.run < 3 {
            self.text(false);
            return;
        }
        self.fence_tail(true);
        self.phase = Phase::Info;
        self.push_info(byte);
    }

    fn push_info(&mut self, byte: u8) {
        if self.marker_byte == b'`' && byte == b'`' {
            // A backtick fence's info string may not contain a backtick.
            self.class.set(FENCE_CHAR, 0);
            self.text(false);
        } else if !matches!(byte, b' ' | b'\t') {
            self.class.set(FENCE_CAN_CLOSE, 0);
            if self.marker_byte == b'~' {
                // Nothing after this can change a tilde fence line.
                self.phase = Phase::Skip;
            }
        }
    }

    /// The token is a fence run of `run`; `can_close` while nothing but
    /// blanks follows it.
    fn fence_tail(&mut self, can_close: bool) {
        let fence_char = match FenceChar::from_byte(self.marker_byte) {
            Some(FenceChar::Backtick) => 1,
            Some(FenceChar::Tilde) => 2,
            None => return,
        };
        self.class.set_tail(Tail::Fence, sat(self.token));
        self.class.set(FENCE_CHAR, fence_char);
        self.class.set(FENCE_CAN_CLOSE, u8::from(can_close));
        self.class.fence_len = u32::try_from(self.run).unwrap_or(u32::MAX);
    }

    fn push_hashes(&mut self, byte: u8) {
        match byte {
            b'#' if self.hashes < 6 => self.hashes += 1,
            b' ' | b'\t' => self.tail(Tail::Heading),
            _ => self.text(false),
        }
    }

    /// The token is a tail whose kind its first bytes decided.
    fn tail(&mut self, tail: Tail) {
        self.class.set_tail(tail, sat(self.token));
        self.phase = if self.brk.alive {
            Phase::Text
        } else {
            Phase::Skip
        };
    }

    // HTML starts.

    fn push_angle(&mut self, byte: u8) {
        match byte {
            b'!' => self.phase = Phase::Bang,
            b'?' => self.html(3),
            b'/' => {
                self.closing = true;
                self.phase = Phase::CloseSlash;
            }
            _ if byte.is_ascii_alphabetic() => self.start_tag(byte),
            _ => self.text(false),
        }
    }

    fn push_bang(&mut self, byte: u8) {
        match byte {
            b'-' => self.phase = Phase::BangDash,
            b'[' => {
                self.tag_len = 0;
                self.phase = Phase::Cdata;
            }
            _ if byte.is_ascii_alphabetic() => self.html(4),
            _ => self.text(false),
        }
    }

    fn push_bang_dash(&mut self, byte: u8) {
        if byte == b'-' {
            self.html(2);
        } else {
            self.text(false);
        }
    }

    fn push_cdata(&mut self, byte: u8) {
        const CDATA: &[u8] = b"CDATA[";
        if CDATA.get(usize::from(self.tag_len)) != Some(&byte) {
            self.text(false);
            return;
        }
        self.tag_len += 1;
        if usize::from(self.tag_len) == CDATA.len() {
            self.html(5);
        }
    }

    fn push_close_slash(&mut self, byte: u8) {
        if byte.is_ascii_alphabetic() {
            self.start_tag(byte);
        } else {
            self.text(false);
        }
    }

    fn start_tag(&mut self, byte: u8) {
        self.tag[0] = byte.to_ascii_lowercase();
        self.tag_len = 1;
        self.phase = Phase::TagName;
    }

    fn push_tag_name(&mut self, byte: u8) {
        if byte.is_ascii_alphanumeric() || byte == b'-' {
            let len = usize::from(self.tag_len);
            if let Some(slot) = self.tag.get_mut(len) {
                *slot = byte.to_ascii_lowercase();
            }
            self.tag_len = self.tag_len.saturating_add(1);
            return;
        }
        self.after_tag_name(Some(byte));
    }

    /// The tag name ended at `next` (`None`: the line end).
    fn after_tag_name(&mut self, next: Option<u8>) {
        let name = self.tag_name();
        let blank_or_end = matches!(next, None | Some(b' ' | b'\t' | b'>'));
        if !self.closing && is_raw_tag(name) && blank_or_end {
            self.html(1);
            return;
        }
        if is_block_tag(name) && (blank_or_end || next == Some(b'/')) {
            if next == Some(b'/') {
                // `/>` ends a block tag; anything else after `/` does not.
                self.phase = Phase::Tag(TagState::Slash);
                self.block_tag_slash = true;
                return;
            }
            self.html(6);
            return;
        }
        if !self.closing && is_raw_tag(name) {
            self.text(false);
            return;
        }
        let state = if self.closing {
            TagState::Close
        } else {
            TagState::Between { spaced: false }
        };
        match next {
            None => self.end_tag(state),
            Some(byte) => self.push_tag(state, byte),
        }
    }

    fn tag_name(&self) -> &[u8] {
        let len = usize::from(self.tag_len);
        if len > self.tag.len() {
            // Longer than any name of interest.
            &[]
        } else {
            &self.tag[..len]
        }
    }

    fn push_tag(&mut self, state: TagState, byte: u8) {
        let blank = matches!(byte, b' ' | b'\t');
        let next = match state {
            TagState::Between { spaced } => match byte {
                _ if blank => Some(TagState::Between { spaced: true }),
                b'/' => Some(TagState::Slash),
                b'>' => Some(TagState::Done),
                _ if spaced && is_attr_start(byte) => Some(TagState::AttrName),
                _ => None,
            },
            TagState::AttrName => match byte {
                _ if is_attr_char(byte) => Some(TagState::AttrName),
                _ if blank => Some(TagState::AfterAttrName),
                b'=' => Some(TagState::BeforeValue),
                b'/' => Some(TagState::Slash),
                b'>' => Some(TagState::Done),
                _ => None,
            },
            TagState::AfterAttrName => match byte {
                _ if blank => Some(TagState::AfterAttrName),
                b'=' => Some(TagState::BeforeValue),
                b'/' => Some(TagState::Slash),
                b'>' => Some(TagState::Done),
                _ if is_attr_start(byte) => Some(TagState::AttrName),
                _ => None,
            },
            TagState::BeforeValue => match byte {
                _ if blank => Some(TagState::BeforeValue),
                b'"' | b'\'' => Some(TagState::Quoted(byte)),
                _ if is_unquoted_char(byte) => Some(TagState::Unquoted),
                _ => None,
            },
            TagState::Unquoted => match byte {
                _ if is_unquoted_char(byte) => Some(TagState::Unquoted),
                _ if blank => Some(TagState::Between { spaced: true }),
                b'>' => Some(TagState::Done),
                _ => None,
            },
            TagState::Quoted(quote) if byte == quote => Some(TagState::AfterQuoted),
            TagState::Quoted(_) => Some(state),
            TagState::AfterQuoted => match byte {
                _ if blank => Some(TagState::Between { spaced: true }),
                b'/' => Some(TagState::Slash),
                b'>' => Some(TagState::Done),
                _ => None,
            },
            TagState::Slash if byte == b'>' => {
                if self.block_tag_slash {
                    self.html(6);
                    return;
                }
                Some(TagState::Done)
            }
            TagState::Slash => None,
            TagState::Done => blank.then_some(TagState::Done),
            TagState::Close => match byte {
                _ if blank => Some(TagState::Close),
                b'>' => Some(TagState::Done),
                _ => None,
            },
        };
        match next {
            Some(next) => self.phase = Phase::Tag(next),
            None => self.text(false),
        }
    }

    /// The line ended in a complete tag's `state`.
    fn end_tag(&mut self, state: TagState) {
        if state == TagState::Done {
            self.html(7);
        } else {
            self.class.set_tail(Tail::Text, sat(self.token));
        }
    }

    /// The token starts an HTML block of `kind`.
    fn html(&mut self, kind: u8) {
        self.class.set(HTML_KIND, kind);
        self.class.set(HTML_CLOSED, 0);
        self.tail(Tail::Html);
        if kind <= 5 {
            // Its end marker may follow on this line, even overlapping the
            // start (`<!-->`, `<?>`): no byte is skipped while it is looked
            // for.
            self.closing_kind = kind;
        }
    }

    // Thematic breaks.

    fn feed_break(&mut self, byte: u8) {
        let brk = &mut self.brk;
        match byte {
            b' ' | b'\t' => {}
            b'-' | b'*' | b'_' if brk.byte == 0 || brk.byte == byte => {
                brk.byte = byte;
                brk.count = brk.count.saturating_add(1);
            }
            _ => brk.alive = false,
        }
    }

    // The end of the line.

    /// Completes the class at the line's end, in place.
    fn end_line(&mut self) {
        if self.phase == Phase::Skip {
            // Skipped text: its class was settled when the skip began (no
            // candidate left, so nothing to add).
            return;
        }
        let end_col = sat(self.col);
        match self.phase {
            Phase::Space => {
                self.class.set_tail(Tail::Blank, end_col);
            }
            Phase::QuoteSpace => {
                self.quote_mark(false);
                if !self.class.overflow() {
                    self.class.set_tail(Tail::Blank, end_col);
                }
            }
            // A marker with nothing but blanks after it: an empty item.
            Phase::Bullet | Phase::Delimiter => self.empty_item(),
            Phase::Run if self.run >= 3 => self.fence_tail(true),
            Phase::Hashes => self.tail(Tail::Heading),
            Phase::TagName => {
                self.after_tag_name(None);
                if let Phase::Tag(state) = self.phase {
                    self.end_tag(state);
                }
            }
            Phase::Tag(state) => self.end_tag(state),
            Phase::Ordinal
            | Phase::Run
            | Phase::Angle
            | Phase::Bang
            | Phase::BangDash
            | Phase::Cdata
            | Phase::CloseSlash => {
                self.class.set_tail(Tail::Text, sat(self.token));
            }
            Phase::Info | Phase::Text | Phase::Skip => {
                if self.class.tail() == Tail::Text {
                    self.class.set(UNDERLINE, u8::from(self.underline != 0));
                    self.class.set(
                        DELIMITER_ROW,
                        u8::from(self.delimiter && self.delimiter_dash && self.delimiter_bar),
                    );
                }
            }
        }
        let mut bits = self.class;
        if self.brk.alive && self.brk.count >= 3 {
            bits.set(MARK_COUNT, self.brk.marks);
            bits.set(OVERFLOW, 0);
            bits.set_tail(Tail::Break, sat(self.brk.col));
            bits.set(UNDERLINE, 0);
            bits.set(DELIMITER_ROW, 0);
        }
        let blank = bits.mark_count() == 0 && bits.tail() == Tail::Blank;
        bits.set(BLANK, u8::from(blank));
        if blank {
            bits.set(INDENT, bits.tail_col());
        }
        self.class.bits = bits.bits;
    }

    fn empty_item(&mut self) {
        let count = usize::from(self.class.mark_count());
        if count == MAX_MARKS {
            self.class.set(OVERFLOW, 1);
            self.class.set_tail(Tail::Text, sat(self.token));
            return;
        }
        let mut flags = Mark::ITEM | Mark::EMPTY;
        if self.marker_byte == b'-' {
            flags |= Mark::SETEXT;
        }
        let content = sat(self.marker_end.saturating_add(1));
        self.class.marks[count] = Mark::new(sat(self.token), content, flags);
        self.class.set(MARK_COUNT, self.class.mark_count() + 1);
        self.class.set_tail(Tail::Blank, sat(self.col));
    }
}

fn sat(col: u16) -> u8 {
    u8::try_from(col).unwrap_or(u8::MAX)
}

/// The kinds (bits 1 to 5) whose end marker ends `recent` (the last bytes,
/// lowercased, ending in `>`), given that `available` bytes were read.
fn ends_here(recent: &[u8; 11], available: u32) -> u8 {
    const MARKERS: [(&[u8], u8); 8] = [
        (b"</script>", 1),
        (b"</pre>", 1),
        (b"</style>", 1),
        (b"</textarea>", 1),
        (b"-->", 2),
        (b"?>", 3),
        (b">", 4),
        (b"]]>", 5),
    ];
    let mut kinds = 0;
    for (marker, kind) in MARKERS {
        let fits = usize::try_from(available).unwrap_or(usize::MAX) >= marker.len();
        if fits && recent.ends_with(marker) {
            kinds |= 1 << kind;
        }
    }
    kinds
}

/// CommonMark's kind 1 tags, whose blocks end at a closing raw tag.
fn is_raw_tag(name: &[u8]) -> bool {
    matches!(name, b"pre" | b"script" | b"style" | b"textarea")
}

/// CommonMark's kind 6 tags (0.31), whose blocks end at a blank line.
fn is_block_tag(name: &[u8]) -> bool {
    matches!(
        name,
        b"address"
            | b"article"
            | b"aside"
            | b"base"
            | b"basefont"
            | b"blockquote"
            | b"body"
            | b"caption"
            | b"center"
            | b"col"
            | b"colgroup"
            | b"dd"
            | b"details"
            | b"dialog"
            | b"dir"
            | b"div"
            | b"dl"
            | b"dt"
            | b"fieldset"
            | b"figcaption"
            | b"figure"
            | b"footer"
            | b"form"
            | b"frame"
            | b"frameset"
            | b"h1"
            | b"h2"
            | b"h3"
            | b"h4"
            | b"h5"
            | b"h6"
            | b"head"
            | b"header"
            | b"hr"
            | b"html"
            | b"iframe"
            | b"legend"
            | b"li"
            | b"link"
            | b"main"
            | b"menu"
            | b"menuitem"
            | b"nav"
            | b"noframes"
            | b"ol"
            | b"optgroup"
            | b"option"
            | b"p"
            | b"param"
            | b"search"
            | b"section"
            | b"summary"
            | b"table"
            | b"tbody"
            | b"td"
            | b"tfoot"
            | b"th"
            | b"thead"
            | b"title"
            | b"tr"
            | b"track"
            | b"ul"
    )
}

fn is_attr_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || matches!(byte, b'_' | b':')
}

fn is_attr_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-')
}

fn is_unquoted_char(byte: u8) -> bool {
    !matches!(
        byte,
        b' ' | b'\t' | b'"' | b'\'' | b'=' | b'<' | b'>' | b'`'
    )
}

/// A byte that can begin something other than plain text: a container
/// marker, a block start, an underline, a delimiter row or a thematic break.
fn is_token_byte(byte: u8) -> bool {
    matches!(
        byte,
        b'-' | b'*' | b'+' | b'>' | b'0'
            ..=b'9' | b'`' | b'~' | b'#' | b'<' | b'=' | b'|' | b':' | b'_'
    )
}
