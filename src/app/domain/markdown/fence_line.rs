//! Streaming line classification over text that arrives in pieces, for the
//! fence state machine (`fence_machine`).
//!
//! The scanner keeps O(1) state per line, so a line split across pieces, or a
//! line of any length, costs no buffering. Only the first bytes of a line
//! decide what it can be: its indentation, a fence run, a block quote or list
//! item marker, or the start of an HTML block. The rest of the line is
//! skipped with `memchr2`, which also finds a carriage return that does not
//! end the line (a lone CR): Markdown breaks the line there, the editor does
//! not.
use super::{FenceChar, FenceMarker};
use std::ops::ControlFlow;

/// How a line starts, besides a fence run: what decides whether the lines
/// after it can belong to a container block or an HTML block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LineStart {
    #[default]
    Plain,
    /// A block quote marker (`>`) after at most three columns.
    Quote,
    /// A list item marker after at most three columns. `content` is the
    /// column where the item's content starts, given only when the marker
    /// certainly starts a list item (a bullet or a `1.` with content on the
    /// line, which can interrupt a paragraph) and nothing but text follows
    /// it; `fence`: the line's fence run follows the marker and opens the
    /// item's content.
    Item { content: Option<u8>, fence: bool },
    /// `<` after at most three columns: an HTML block may start. A `bounded`
    /// one ends at the next blank line (or the line was ordinary text). An
    /// unbounded one (`<script`, `<pre`, `<style`, `<textarea`, `<?`, `<!`,
    /// or a comment that does not end on this line) ends at a marker this
    /// scanner does not look for.
    Html { bounded: bool },
}

/// What one line can be, as far as fenced code blocks are concerned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LineClass {
    /// The line's fence run: right after the leading whitespace, or right
    /// after a list marker (see [`LineStart::Item`]).
    fence: Option<FenceMarker>,
    /// Columns of leading whitespace (a tab advances to the next multiple
    /// of four), saturating.
    pub(crate) indent: u8,
    /// Nothing but whitespace.
    pub(crate) blank: bool,
    /// A carriage return followed by anything but the line feed.
    pub(crate) lone_cr: bool,
    pub(crate) start: LineStart,
}

impl LineClass {
    /// The line's marker as a code fence line at the top level: at most
    /// three columns of indentation.
    #[must_use]
    pub(crate) fn top_level_fence(&self) -> Option<FenceMarker> {
        self.run().filter(|_| self.indent <= 3)
    }

    /// A fence run right after the leading whitespace, at any indentation.
    #[must_use]
    pub(crate) fn run(&self) -> Option<FenceMarker> {
        self.fence
            .filter(|_| !matches!(self.start, LineStart::Item { fence: true, .. }))
    }

    /// The fence run that opens a list item's content on its marker line.
    #[must_use]
    pub(crate) fn item_fence(&self) -> Option<FenceMarker> {
        self.fence
            .filter(|_| matches!(self.start, LineStart::Item { fence: true, .. }))
    }

    /// No fence run, no block start and no lone CR: at the top level and in
    /// a top-level fenced block, the line changes nothing.
    #[must_use]
    pub(crate) fn is_inert(&self) -> bool {
        self.fence.is_none() && self.start == LineStart::Plain && !self.lone_cr
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    /// Reading leading whitespace.
    #[default]
    Indent,
    /// Reading the run of fence characters.
    Run,
    /// After a run of at least three: the info string or trailing blanks.
    Rest,
    /// A tilde fence line with an info string: it opens but cannot close.
    OpenOnly,
    /// After `-`, `*` or `+`.
    Bullet,
    /// In the digits of an ordered list marker.
    Ordinal,
    /// After an ordered marker's `.` or `)`.
    Delimiter,
    /// Whitespace after a list marker.
    MarkerSpace,
    /// The bytes after `<`.
    Html,
    /// In an HTML comment opened on this line.
    Comment,
    /// Nothing more to learn; skip to the end of the line.
    Skip,
}

/// Classifies lines fed as byte pieces. Line breaks are `\n` only, as in the
/// piece tree's line index; a `\r` right before it belongs to the break.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FenceLineScanner {
    phase: Phase,
    indent: u8,
    nonblank: bool,
    // The fence run.
    marker: u8,
    run: usize,
    rest_is_blank: bool,
    /// The fence run follows a list marker.
    in_item: bool,
    // A list marker.
    marker_end: u8,
    spaces: u8,
    digits: u8,
    numbered_one: bool,
    zeros_only: bool,
    certain: bool,
    // An HTML start: the tag name read so far.
    tag: [u8; 9],
    tag_len: u8,
    dashes: u8,
    start: LineStart,
    pending_cr: bool,
    lone_cr: bool,
}

impl FenceLineScanner {
    /// Feeds `bytes`. For every `\n`, `on_line` receives the classification of
    /// the line it ends; returning `Break` stops feeding at once (the rest of
    /// `bytes` is ignored and the scanner state is then unspecified). Bytes
    /// after the last `\n` stay pending as the start of the next line.
    pub(crate) fn feed(
        &mut self,
        bytes: &[u8],
        mut on_line: impl FnMut(LineClass) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        // Text without carriage returns (LF files) looks for line feeds only.
        // A CR the previous piece ended with is decided by this one.
        let has_cr = self.pending_cr || memchr::memchr(b'\r', bytes).is_some();
        let mut index = 0;
        while let Some(&byte) = bytes.get(index) {
            if has_cr && self.pending_cr {
                self.pending_cr = false;
                self.lone_cr |= byte != b'\n';
            }
            let Some((step, end)) = self.advance(byte, bytes, index, has_cr) else {
                return ControlFlow::Continue(());
            };
            index += step;
            match end {
                b'\n' => on_line(self.finish_line())?,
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
        if matches!(self.phase, Phase::Skip | Phase::OpenOnly) {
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

    /// Ends the pending line (end of text, or a `\n` seen by the caller) and
    /// returns its classification. The scanner is ready for the next line. A
    /// `\r` that ends the text ends the line.
    pub(crate) fn finish_line(&mut self) -> LineClass {
        let result = self.result();
        *self = Self::default();
        result
    }

    fn push(&mut self, byte: u8) {
        match self.phase {
            Phase::Indent => self.push_indent(byte),
            Phase::Run if byte == self.marker => self.run = self.run.saturating_add(1),
            Phase::Run if self.run < 3 => self.phase = Phase::Skip,
            Phase::Run => {
                self.phase = Phase::Rest;
                self.rest_is_blank = true;
                self.push_rest(byte);
            }
            Phase::Rest => self.push_rest(byte),
            Phase::Bullet | Phase::Delimiter => self.push_after_marker(byte),
            Phase::Ordinal => self.push_ordinal(byte),
            Phase::MarkerSpace => self.push_marker_space(byte),
            Phase::Html => self.push_html(byte),
            Phase::Comment => self.push_comment(byte),
            Phase::OpenOnly | Phase::Skip => {}
        }
    }

    fn push_indent(&mut self, byte: u8) {
        match byte {
            b' ' => self.indent = self.indent.saturating_add(1),
            b'\t' => self.indent = self.indent.saturating_add(4 - self.indent % 4),
            _ => {
                self.nonblank = true;
                self.push_first(byte);
            }
        }
    }

    /// The first byte after the leading whitespace.
    fn push_first(&mut self, byte: u8) {
        let block_start = self.indent <= 3;
        self.phase = match byte {
            b'`' | b'~' => {
                self.marker = byte;
                self.run = 1;
                Phase::Run
            }
            b'>' if block_start => {
                self.start = LineStart::Quote;
                Phase::Skip
            }
            b'-' | b'*' | b'+' if block_start => {
                self.marker_end = self.indent.saturating_add(1);
                self.certain = true;
                Phase::Bullet
            }
            b'0'..=b'9' if block_start => {
                self.digits = 1;
                self.zeros_only = byte == b'0';
                self.numbered_one = byte == b'1';
                Phase::Ordinal
            }
            b'<' if block_start => Phase::Html,
            _ => Phase::Skip,
        };
    }

    fn push_ordinal(&mut self, byte: u8) {
        match byte {
            b'0'..=b'9' if self.digits < 9 => {
                self.digits += 1;
                self.numbered_one = self.zeros_only && byte == b'1';
                self.zeros_only &= byte == b'0';
            }
            b'.' | b')' => {
                self.marker_end = self.indent.saturating_add(self.digits + 1);
                self.certain = self.numbered_one;
                self.phase = Phase::Delimiter;
            }
            _ => self.phase = Phase::Skip,
        }
    }

    /// The byte after a bullet or an ordered marker's delimiter: a list item
    /// needs whitespace there.
    fn push_after_marker(&mut self, byte: u8) {
        self.phase = Phase::Skip;
        if matches!(byte, b' ' | b'\t') {
            self.start = LineStart::Item {
                content: None,
                fence: false,
            };
            self.phase = Phase::MarkerSpace;
            self.push_marker_space(byte);
        }
    }

    fn push_marker_space(&mut self, byte: u8) {
        match byte {
            b' ' => self.spaces = self.spaces.saturating_add(1),
            // A tab after the marker: the content's column is not tracked.
            b'\t' => self.spaces = u8::MAX,
            _ => self.push_item_content(byte),
        }
    }

    /// The first byte of a list item's content.
    fn push_item_content(&mut self, byte: u8) {
        self.phase = Phase::Skip;
        let column = match self.spaces {
            1..=4 => self.marker_end.checked_add(self.spaces),
            // Five or more spaces: the content is indented code after one.
            5..=8 => self.marker_end.checked_add(1),
            _ => None,
        };
        let nested = matches!(byte, b'>' | b'-' | b'*' | b'+' | b'0'..=b'9');
        let content = column.filter(|_| self.certain && !nested);
        self.start = LineStart::Item {
            content,
            fence: false,
        };
        if matches!(byte, b'`' | b'~') && self.spaces <= 4 {
            self.marker = byte;
            self.run = 1;
            self.in_item = true;
            self.phase = Phase::Run;
        }
    }

    fn push_html(&mut self, byte: u8) {
        let len = usize::from(self.tag_len);
        if len == 0 && matches!(byte, b'!' | b'?') {
            self.tag[0] = byte;
            self.tag_len = 1;
            return;
        }
        if self.tag[0] == b'!' && len < 3 && byte == b'-' {
            self.tag[len] = byte;
            self.tag_len += 1;
            if self.tag_len == 3 {
                self.dashes = 2;
                self.phase = Phase::Comment;
            }
            return;
        }
        if byte.is_ascii_alphabetic() && len < self.tag.len() && self.tag[0] != b'!' {
            self.tag[len] = byte.to_ascii_lowercase();
            self.tag_len += 1;
            return;
        }
        self.start = LineStart::Html {
            bounded: self.html_bounded(Some(byte)),
        };
        self.phase = Phase::Skip;
    }

    /// Whether the HTML start read so far, ended by `next` (`None`: the end
    /// of the line), ends at a blank line.
    fn html_bounded(&self, next: Option<u8>) -> bool {
        let tag = self
            .tag
            .get(..usize::from(self.tag_len))
            .unwrap_or_default();
        if matches!(tag.first(), Some(b'!' | b'?')) {
            return false;
        }
        let raw = matches!(tag, b"script" | b"pre" | b"style" | b"textarea");
        !(raw && matches!(next, None | Some(b' ' | b'\t' | b'>')))
    }

    fn push_comment(&mut self, byte: u8) {
        match byte {
            b'-' => self.dashes = self.dashes.saturating_add(1),
            // The comment ends on this line: the line is ordinary.
            b'>' if self.dashes >= 2 => {
                self.start = LineStart::Plain;
                self.phase = Phase::Skip;
            }
            _ => self.dashes = 0,
        }
    }

    fn push_rest(&mut self, byte: u8) {
        if self.marker == b'`' && byte == b'`' {
            // A backtick fence's info string may not contain a backtick.
            self.phase = Phase::Skip;
        } else if !matches!(byte, b' ' | b'\t') {
            self.rest_is_blank = false;
            if self.marker == b'~' {
                self.phase = Phase::OpenOnly;
            }
        }
    }

    fn result(&self) -> LineClass {
        let fence = self.fence_marker();
        let start = match self.phase {
            Phase::Html => LineStart::Html {
                bounded: self.html_bounded(None),
            },
            Phase::Comment => LineStart::Html { bounded: false },
            // A marker with nothing after it: an empty item.
            Phase::Bullet | Phase::Delimiter => LineStart::Item {
                content: None,
                fence: false,
            },
            _ => self.start,
        };
        let start = match start {
            LineStart::Item { content, .. } if self.in_item => LineStart::Item {
                content,
                fence: fence.is_some(),
            },
            start => start,
        };
        LineClass {
            fence,
            indent: self.indent,
            blank: !self.nonblank,
            lone_cr: self.lone_cr,
            start,
        }
    }

    fn fence_marker(&self) -> Option<FenceMarker> {
        let marker = FenceChar::from_byte(self.marker)?;
        let can_close = match self.phase {
            Phase::Run if self.run >= 3 => true,
            Phase::Rest => self.rest_is_blank,
            Phase::OpenOnly => false,
            _ => return None,
        };
        Some(FenceMarker {
            marker,
            length: self.run,
            can_close,
        })
    }
}
