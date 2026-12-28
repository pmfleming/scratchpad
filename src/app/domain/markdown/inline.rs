//! Inline Markdown on one line: code spans, emphasis, strong emphasis and links.
//!
//! Pure over `&str`, like the line classifiers. The editor styles what this
//! finds without moving a character, so the scanner is strict and stays on
//! the text it is given (a line, or one cell of a grid table):
//!
//! - Code spans (a backtick run, closed by the next run of the same length)
//!   are found first, left to right; nothing inside one is emphasis.
//! - `*` and `_` runs open and close emphasis by the CommonMark rules: the
//!   flanking test, `_` not inside a word, the rule of three, and the
//!   delimiter stack (so `**a *b* c**` nests and `***a***` is both).
//! - `[text](address "title")`, `![text](address)`, `<address>` and a bare
//!   `https://`, `http://` or `mailto:` address are links; nothing inside an
//!   address is emphasis.
//! - A backslash before an ASCII punctuation character makes it literal.
//! - Unmatched or ambiguous runs stay literal.
//!
//! Departures from CommonMark, all towards leaving text literal:
//!
//! - Emphasis and code spans open and close on one line (in a table, in one
//!   cell): a slice never needs text above it.
//! - A backtick run longer than [`MAX_CODE_RUN`] is literal.
//! - At most [`MAX_OPEN_DELIMITERS`] runs wait to be closed; the rest of the
//!   line after that is literal. A line holds at most the matches its
//!   [`InlineSpans`] has room for ([`MAX_INLINE_MATCHES`] by default, and
//!   [`MAX_SLICE_INLINE_MATCHES`] for the lines of a slice together); later
//!   text is literal.
//! - Punctuation is ASCII punctuation and every non-ASCII character that is
//!   neither alphanumeric nor whitespace (so combining marks count too).
//! - Links by reference (`[text][name]`) and raw HTML are not recognised:
//!   their characters take part in emphasis as ordinary text.
//! - Emphasis that opens before a link may close in its text.
//!
//! Every pass is linear in the text's bytes: a backtick run that found no
//! closer is remembered by its length, and each closer looks at no more than
//! the waiting runs above the bottom its kind already failed at.
use super::link::{self, Link};
use std::ops::Range;

/// Matches (emphasis, code spans or links) one line may hold, the cells of a table
/// row together; past it, the rest of the line is literal. Per line, so a
/// line is styled the same whichever lines are laid out with it.
pub(crate) const MAX_INLINE_MATCHES: usize = 128;
/// Matches the lines laid out at once may hold together: a bound on the
/// layout's sections that only text built to be dense reaches (prose with a
/// span every few words stays far below it in the tallest view).
pub(crate) const MAX_SLICE_INLINE_MATCHES: usize = 4096;
/// Delimiter runs that may wait for a closer at once (nesting depth).
pub(crate) const MAX_OPEN_DELIMITERS: usize = 32;
/// The longest backtick run that can open a code span.
pub(crate) const MAX_CODE_RUN: usize = 32;

/// What a span of a line is drawn as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InlineKind {
    /// The characters of a code span's or an emphasis's delimiters.
    Marker,
    /// A whole code span, its backticks included.
    Code,
    /// The text between the delimiters of strong emphasis.
    Strong,
    /// The text between the delimiters of emphasis.
    Italic,
    /// The text of a link, or its address where it has no text.
    Link,
}

/// A span of the scanned text, in bytes of the line it was scanned from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlineSpan {
    pub(crate) bytes: Range<usize>,
    pub(crate) kind: InlineKind,
}

/// The spans found so far on a line, and the room left for more.
pub(crate) struct InlineSpans {
    pub(crate) spans: Vec<InlineSpan>,
    /// A link that others are in comes after them.
    pub(crate) links: Vec<Link>,
    /// Matches a line may hold.
    line_limit: usize,
    /// Matches the lines scanned with this value may still hold together.
    slice_left: usize,
    /// The room the current line started with.
    line_room: usize,
    matches_left: usize,
    openers: Vec<Delimiter>,
    brackets: Vec<Bracket>,
}

impl Default for InlineSpans {
    fn default() -> Self {
        Self::with_limits(MAX_INLINE_MATCHES, MAX_SLICE_INLINE_MATCHES)
    }
}

impl InlineSpans {
    /// Room for `matches` matches on one line.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_capacity(matches: usize) -> Self {
        Self::with_limits(matches, usize::MAX)
    }

    /// Room for `line` matches per line and `slice` in all.
    fn with_limits(line: usize, slice: usize) -> Self {
        let room = line.min(slice);
        Self {
            spans: Vec::new(),
            links: Vec::new(),
            line_limit: line,
            slice_left: slice,
            line_room: room,
            matches_left: room,
            openers: Vec::new(),
            brackets: Vec::new(),
        }
    }

    /// Starts the next line: no spans, and the room for its matches. The
    /// vectors keep their memory.
    pub(crate) fn begin_line(&mut self) {
        self.spans.clear();
        self.links.clear();
        let used = self.line_room - self.matches_left;
        self.slice_left = self.slice_left.saturating_sub(used);
        self.line_room = self.line_limit.min(self.slice_left);
        self.matches_left = self.line_room;
    }

    /// Scans `text`, which starts at byte `base` of its line, and appends
    /// its spans.
    pub(crate) fn scan(&mut self, text: &str, base: usize) {
        if self.matches_left == 0 || !may_hold_spans(text) {
            return;
        }
        self.openers.clear();
        self.brackets.clear();
        let mut scanner = Scanner {
            text,
            base,
            out: self,
            bottoms: [0; 12],
            no_closer: [false; MAX_CODE_RUN + 1],
            fuel: text.len() * 4,
        };
        scanner.run(link::may_hold_links(text));
    }

    fn push(&mut self, bytes: Range<usize>, kind: InlineKind) {
        self.spans.push(InlineSpan { bytes, kind });
    }

    /// Records emphasis (one delimiter character each side, `used`) or strong
    /// emphasis (two) around `content`: its delimiters, then its text.
    fn push_emphasis(&mut self, content: Range<usize>, used: usize) {
        let kind = if used == 2 {
            InlineKind::Strong
        } else {
            InlineKind::Italic
        };
        self.matches_left -= 1;
        self.push(content.start - used..content.start, InlineKind::Marker);
        self.push(content.end..content.end + used, InlineKind::Marker);
        self.push(content, kind);
    }
}

/// Whether `text` holds a byte that can start a span (a backtick, `*` or `_`)
/// or what a link has: text without them has no span.
pub(crate) fn may_hold_spans(text: &str) -> bool {
    memchr::memchr3(b'`', b'*', b'_', text.as_bytes()).is_some() || link::may_hold_links(text)
}

/// The first byte of `bytes` that can start or end a span.
fn next_mark(bytes: &[u8], links: bool) -> Option<usize> {
    if !links {
        return memchr::memchr3(b'`', b'*', b'_', bytes);
    }
    bytes.iter().position(|byte| {
        matches!(
            byte,
            b'`' | b'*' | b'_' | b'[' | b']' | b'<' | b'h' | b'H' | b'm' | b'M'
        )
    })
}

/// A `[` that may be where a link starts.
#[derive(Clone, Copy, Debug)]
struct Bracket {
    at: usize,
    /// Emphasis runs that waited before it.
    openers: usize,
}

/// A run of `*` or `_`, shrinking as its characters are matched: an opener
/// gives up its last characters, a closer its first.
#[derive(Clone, Copy, Debug)]
struct Delimiter {
    byte: u8,
    start: usize,
    end: usize,
    /// Length of the whole run as written.
    written: usize,
    can_open: bool,
    can_close: bool,
}

impl Delimiter {
    fn len(&self) -> usize {
        self.end - self.start
    }

    /// The openers-bottom slot of a closer: its character, its length mod
    /// 3 and whether it can open.
    fn slot(&self) -> usize {
        usize::from(self.byte == b'_') * 6 + (self.written % 3) * 2 + usize::from(self.can_open)
    }

    /// Whether this opener may close `closer` (the rule of three).
    fn pairs_with(&self, closer: &Delimiter) -> bool {
        self.byte == closer.byte
            && !((self.can_close || closer.can_open)
                && (self.written + closer.written).is_multiple_of(3)
                && !(self.written.is_multiple_of(3) && closer.written.is_multiple_of(3)))
    }
}

struct Scanner<'a> {
    text: &'a str,
    base: usize,
    out: &'a mut InlineSpans,
    /// Per closer slot: waiting runs below this index cannot close it.
    bottoms: [usize; 12],
    /// Backtick run lengths with no run of the same length further on.
    no_closer: [bool; MAX_CODE_RUN + 1],
    /// Bytes that may still be read for addresses that turn out to be none.
    fuel: usize,
}

impl Scanner<'_> {
    fn run(&mut self, links: bool) {
        let bytes = self.text.as_bytes();
        let mut at = 0;
        while self.out.matches_left > 0 {
            let Some(found) = next_mark(&bytes[at..], links) else {
                return;
            };
            let start = at + found;
            if escaped(&bytes[at..start]) {
                at = start + 1;
                continue;
            }
            at = match bytes[start] {
                b'`' => self.code_span(start, run_end(bytes, start)),
                b'*' | b'_' => {
                    let end = run_end(bytes, start);
                    if !self.delimiter(start, end) {
                        return;
                    }
                    end
                }
                b'[' => self.open_bracket(start),
                b']' => self.close_bracket(start),
                b'<' => self.address_in_angles(start),
                _ => self.bare_address(start),
            };
        }
    }

    /// A backtick run at `start..end`: the end of its code span, or of the
    /// run when it opens none.
    fn code_span(&mut self, start: usize, end: usize) -> usize {
        let length = end - start;
        if length > MAX_CODE_RUN || self.no_closer[length] {
            return end;
        }
        let Some(close) = closing_run(self.text.as_bytes(), end, length) else {
            self.no_closer[length] = true;
            return end;
        };
        let base = self.base;
        self.out.matches_left -= 1;
        self.out.push(base + start..base + end, InlineKind::Marker);
        self.out
            .push(base + close..base + close + length, InlineKind::Marker);
        self.out
            .push(base + start..base + close + length, InlineKind::Code);
        close + length
    }

    fn open_bracket(&mut self, at: usize) -> usize {
        let brackets = &mut self.out.brackets;
        if brackets.len() == MAX_OPEN_DELIMITERS {
            brackets.remove(0);
        }
        let openers = self.out.openers.len();
        brackets.push(Bracket { at, openers });
        at + 1
    }

    /// A `]` at `at`: the end of its link, or of itself when it ends the text
    /// of none.
    fn close_bracket(&mut self, at: usize) -> usize {
        let Some(open) = self.out.brackets.pop() else {
            return at + 1;
        };
        let bytes = self.text.as_bytes();
        if bytes.get(at + 1) != Some(&b'(') || self.fuel == 0 {
            return at + 1;
        }
        let (address, end) = match link::destination(self.text, at + 2) {
            Ok(found) => found,
            Err(read) => {
                self.fuel = self.fuel.saturating_sub(read);
                return at + 1;
            }
        };
        let image = open.at > 0 && bytes[open.at - 1] == b'!';
        if !image {
            // A link has no other link in its text, but may have an image.
            self.out.brackets.clear();
        }
        self.drop_openers(open.openers);
        let text = open.at + 1..at;
        let shown = if text.is_empty() {
            address.clone()
        } else {
            text
        };
        self.push_link(open.at..end, shown, address);
        end
    }

    /// A `<` at `at`: the end of the address in angle brackets, or its own.
    fn address_in_angles(&mut self, at: usize) -> usize {
        let Some(address) = link::in_angles(self.text, at + 1) else {
            return at + 1;
        };
        let end = address.end + 1;
        self.push_link(at..end, address.clone(), address);
        end
    }

    /// The end of the address that starts at `at`, or of its first letter.
    fn bare_address(&mut self, at: usize) -> usize {
        if self.fuel == 0 {
            return at + 1;
        }
        let end = match link::bare_address(self.text, at) {
            Ok(end) => end,
            Err(read) => {
                self.fuel = self.fuel.saturating_sub(read);
                return at + 1;
            }
        };
        self.push_link(at..end, at..end, at..end);
        end
    }

    /// Records the link `whole`, all of it a marker but for `shown`.
    fn push_link(&mut self, whole: Range<usize>, shown: Range<usize>, address: Range<usize>) {
        let base = self.base;
        let placed = |range: Range<usize>| base + range.start..base + range.end;
        let out = &mut *self.out;
        out.matches_left -= 1;
        for marker in [whole.start..shown.start, shown.end..whole.end] {
            if !marker.is_empty() {
                out.push(placed(marker), InlineKind::Marker);
            }
        }
        out.push(placed(shown.clone()), InlineKind::Link);
        out.links.push(Link {
            whole: placed(whole),
            shown: placed(shown),
            address: placed(address),
        });
    }

    /// Drops the waiting runs from `index` on.
    fn drop_openers(&mut self, index: usize) {
        self.out.openers.truncate(index);
        let waiting = self.out.openers.len();
        for bottom in &mut self.bottoms {
            *bottom = (*bottom).min(waiting);
        }
    }

    /// An emphasis run at `start..end`: closes what it can, then waits as
    /// an opener. False when no more openers may wait (the rest is literal).
    fn delimiter(&mut self, start: usize, end: usize) -> bool {
        let (can_open, can_close) = flanking(self.text, start, end);
        let mut run = Delimiter {
            byte: self.text.as_bytes()[start],
            start,
            end,
            written: end - start,
            can_open,
            can_close,
        };
        if run.can_close {
            self.close(&mut run);
        }
        if run.len() == 0 || !run.can_open {
            return true;
        }
        if self.out.openers.len() == MAX_OPEN_DELIMITERS {
            return false;
        }
        self.out.openers.push(run);
        true
    }

    /// Matches `closer` with the nearest waiting openers it pairs with,
    /// until it is used up or none is left.
    fn close(&mut self, closer: &mut Delimiter) {
        while closer.len() > 0 && self.out.matches_left > 0 {
            let slot = closer.slot();
            let waiting = self.out.openers.len();
            let bottom = self.bottoms[slot].min(waiting);
            let Some(index) = (bottom..waiting)
                .rev()
                .find(|&index| self.out.openers[index].pairs_with(closer))
            else {
                self.bottoms[slot] = waiting;
                return;
            };
            self.out.openers.truncate(index + 1);
            self.emit(index, closer);
        }
    }

    /// Emits the match of waiting opener `index` with `closer` and uses up
    /// their characters.
    fn emit(&mut self, index: usize, closer: &mut Delimiter) {
        let opener = &mut self.out.openers[index];
        let used = if opener.len() >= 2 && closer.len() >= 2 {
            2
        } else {
            1
        };
        let content = opener.end..closer.start;
        opener.end -= used;
        closer.start += used;
        let waiting = index + usize::from(opener.len() > 0);
        self.out
            .push_emphasis(self.base + content.start..self.base + content.end, used);
        self.drop_openers(waiting);
    }
}

/// Whether the character after `before` is escaped: `before` ends with an
/// odd run of backslashes.
fn escaped(before: &[u8]) -> bool {
    before
        .iter()
        .rev()
        .take_while(|byte| **byte == b'\\')
        .count()
        % 2
        == 1
}

/// Where the run of the byte at `start` ends.
fn run_end(bytes: &[u8], start: usize) -> usize {
    let byte = bytes[start];
    start
        + bytes[start..]
            .iter()
            .take_while(|other| **other == byte)
            .count()
}

/// The start of the first backtick run of exactly `length` at or after
/// `from` (escapes do not apply inside a code span).
fn closing_run(bytes: &[u8], from: usize, length: usize) -> Option<usize> {
    let mut at = from;
    while let Some(found) = memchr::memchr(b'`', &bytes[at..]) {
        let start = at + found;
        let end = run_end(bytes, start);
        if end - start == length {
            return Some(start);
        }
        at = end;
    }
    None
}

/// Whether the run at `start..end` can open and can close emphasis.
fn flanking(text: &str, start: usize, end: usize) -> (bool, bool) {
    let before = Around::of(text[..start].chars().next_back());
    let after = Around::of(text[end..].chars().next());
    let left = after.flanks(before);
    let right = before.flanks(after);
    if text.as_bytes()[start] == b'*' {
        return (left, right);
    }
    (
        left && (!right || before.punctuation),
        right && (!left || after.punctuation),
    )
}

/// The character on one side of a delimiter run, as the flanking test
/// sees it (the start or end of the text counts as whitespace).
#[derive(Clone, Copy)]
struct Around {
    space: bool,
    punctuation: bool,
}

impl Around {
    fn of(c: Option<char>) -> Self {
        Self {
            space: c.is_none_or(char::is_whitespace),
            punctuation: c.is_some_and(is_punctuation),
        }
    }

    /// Whether a run with this on its inner side and `outer` on the other
    /// flanks toward this side (left-flanking when this is after the run).
    fn flanks(self, outer: Self) -> bool {
        !self.space && (!self.punctuation || outer.space || outer.punctuation)
    }
}

fn is_punctuation(c: char) -> bool {
    c.is_ascii_punctuation() || (!c.is_ascii() && !c.is_alphanumeric() && !c.is_whitespace())
}
