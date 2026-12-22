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
mod class;
mod html;

pub(crate) use class::{LineClass, Mark, Tail};

use super::FenceChar;
use class::{
    BLANK, DELIMITER_ROW, ENDS, FENCE_CAN_CLOSE, FENCE_CHAR, HTML_CLOSED, INDENT, LONE_CR,
    MARK_COUNT, OVERFLOW, UNDERLINE,
};
use html::{TagState, ends_here};
use std::ops::ControlFlow;

/// Container markers one line can hold; more make the line `overflow`.
pub(crate) const MAX_MARKS: usize = 4;
/// Markers start at most this many columns in.
const MAX_MARKER_COLUMN: u16 = 100;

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
            if has_cr {
                self.settle_cr(byte);
            }
            let Some((step, end)) = self.advance(byte, bytes, index, has_cr) else {
                return ControlFlow::Continue(());
            };
            index += step;
            match end {
                b'\n' => self.line_break(&mut on_line)?,
                b'\r' => self.pending_cr = true,
                _ => {}
            }
        }
        ControlFlow::Continue(())
    }

    /// A CR the previous byte was is a line break only before a `\n`.
    #[inline(always)]
    fn settle_cr(&mut self, byte: u8) {
        if self.pending_cr {
            self.pending_cr = false;
            if byte != b'\n' {
                self.class.set(LONE_CR, 1);
            }
        }
    }

    /// A `\n` ended the line: `on_line` gets its class, and says which end
    /// markers the next one is read for.
    #[inline(always)]
    fn line_break(
        &mut self,
        on_line: &mut impl FnMut(&LineClass) -> ControlFlow<(), u8>,
    ) -> ControlFlow<()> {
        // The class is lent where it was built: copying it whole right after
        // its last fields were written would stall on them.
        self.end_line();
        let flow = on_line(&self.class);
        self.reset_line();
        let wanted = match flow {
            ControlFlow::Continue(wanted) => wanted,
            ControlFlow::Break(()) => return ControlFlow::Break(()),
        };
        self.wanted = wanted;
        self.remembering = wanted != 0;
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

    #[inline]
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
    #[inline]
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

    #[inline]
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
            self.plain_token();
            return;
        }
        self.simple = false;
        self.begin_token(byte);
        if self.col > MAX_MARKER_COLUMN {
            self.text(false);
            return;
        }
        self.advance_column(byte);
        if let Some(phase) = self.token_phase(byte) {
            self.phase = phase;
        }
    }

    /// Most lines: text from this byte on, which nothing after it can change
    /// (no marker, block start, underline, delimiter row or thematic break
    /// begins with it).
    #[inline]
    fn plain_token(&mut self) {
        let col = sat(self.col);
        if self.class.mark_count() == 0 {
            self.class.set(INDENT, col);
        }
        self.class.set_tail(Tail::Text, col);
        self.brk.alive = false;
        self.phase = Phase::Skip;
    }

    /// Notes where a token that may be more than text starts, and starts a
    /// thematic break there if the byte can begin one.
    #[inline]
    fn begin_token(&mut self, byte: u8) {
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
    }

    /// The phase a token's first byte leads to; `None` when the byte
    /// settled the token as text.
    #[inline]
    fn token_phase(&mut self, byte: u8) -> Option<Phase> {
        match byte {
            b'>' => Some(Phase::QuoteSpace),
            b'-' | b'*' | b'+' => {
                self.marker_byte = byte;
                self.marker_end = self.col;
                Some(Phase::Bullet)
            }
            b'0'..=b'9' => {
                self.digits = 1;
                self.zeros_only = byte == b'0';
                self.value_one = byte == b'1';
                Some(Phase::Ordinal)
            }
            b'`' | b'~' => {
                self.marker_byte = byte;
                self.run = 1;
                Some(Phase::Run)
            }
            b'#' => {
                self.hashes = 1;
                Some(Phase::Hashes)
            }
            b'<' => {
                self.since_angle = 1;
                self.remembering = true;
                Some(Phase::Angle)
            }
            _ => {
                self.text_token(byte);
                None
            }
        }
    }

    /// A token that is text from its first byte, which may still begin an
    /// underline (`=`) or a delimiter row (`|`, `:`).
    #[inline]
    fn text_token(&mut self, byte: u8) {
        match byte {
            b'=' => self.start_text(b'=', false),
            b'|' | b':' => {
                self.start_text(0, true);
                self.delimiter_bar = true;
            }
            _ => self.text(false),
        }
    }

    /// The token is text whose first byte was read: `underline` the byte of
    /// a possible underline run, `delimiter` whether it may be a delimiter
    /// row.
    #[inline]
    fn start_text(&mut self, underline: u8, delimiter: bool) {
        self.class.set_tail(Tail::Text, sat(self.token));
        self.underline = underline;
        self.delimiter = delimiter;
        self.phase = Phase::Text;
        self.settle_text();
    }

    /// The token is text with no candidate of its own. `overflow`: it is
    /// the rest of a line with too many markers.
    #[inline]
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
    #[inline]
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
    #[inline]
    fn push_mark(&mut self, mark: Mark) {
        let count = usize::from(self.class.mark_count());
        if count == MAX_MARKS {
            self.text(true);
            return;
        }
        self.class.marks[count] = mark;
        self.class.set(MARK_COUNT, self.class.mark_count() + 1);
    }

    #[inline]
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
    #[inline]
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

    // Thematic breaks.

    #[inline]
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
    #[inline]
    fn end_line(&mut self) {
        if self.phase == Phase::Skip {
            // Skipped text: its class was settled when the skip began (no
            // candidate left, so nothing to add).
            return;
        }
        self.end_phase();
        self.settle_line();
    }

    /// Completes the token the line ended in.
    #[inline]
    fn end_phase(&mut self) {
        match self.phase {
            Phase::Space => self.class.set_tail(Tail::Blank, sat(self.col)),
            Phase::QuoteSpace => {
                self.quote_mark(false);
                if !self.class.overflow() {
                    self.class.set_tail(Tail::Blank, sat(self.col));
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
            Phase::Info | Phase::Text | Phase::Skip => self.end_text(),
            // A token cut short: text.
            _ => self.class.set_tail(Tail::Text, sat(self.token)),
        }
    }

    /// Text's whole-line candidates, decided at its end.
    #[inline]
    fn end_text(&mut self) {
        if self.class.tail() == Tail::Text {
            self.class.set(UNDERLINE, u8::from(self.underline != 0));
            let row = self.delimiter && self.delimiter_dash && self.delimiter_bar;
            self.class.set(DELIMITER_ROW, u8::from(row));
        }
    }

    /// A thematic break that ran to the end replaces the tokens it covers;
    /// then whether the line is blank. Written in one store.
    #[inline]
    fn settle_line(&mut self) {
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

/// A byte that can begin something other than plain text: a container
/// marker, a block start, an underline, a delimiter row or a thematic break.
fn is_token_byte(byte: u8) -> bool {
    matches!(
        byte,
        b'-' | b'*' | b'+' | b'>' | b'0'
            ..=b'9' | b'`' | b'~' | b'#' | b'<' | b'=' | b'|' | b':' | b'_'
    )
}
