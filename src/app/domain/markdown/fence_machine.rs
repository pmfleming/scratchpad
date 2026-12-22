//! The fence state machine: classified lines in, each line's place in the
//! document's block structure out, as far as it can be proven.
//!
//! The machine follows CommonMark's block algorithm for what decides where
//! fenced code is: block quotes, list items, fenced code, HTML blocks and
//! indented code. It keeps the open containers (up to [`MAX_DEPTH`], each a
//! quote or an item's width past its parent's content), the open leaf block
//! (fenced code, an HTML block or indented code) and whether a paragraph is
//! open, which decides lazy continuation lines and what may interrupt them.
//! Where it cannot tell (a paragraph that may or may not be open, more
//! containers than it tracks) it is **unsure**: containers are unknown, but
//! no top-level fenced code or HTML block can be open. It becomes sure again
//! at a line that ends every container: a column-0 line after a blank line,
//! a column-0 fence, heading, thematic break or HTML block start, or a
//! column-0 list item that may interrupt a paragraph. A fence or raw HTML
//! start that it cannot place while unsure, a lone carriage return (Markdown
//! breaks the line there, the editor does not) and a fence run longer than
//! 65,535 lose the state for the rest of the document.
//!
//! Lines are labelled from the state: prose is `Outside` at the top level
//! and `Contained` in a list item or block quote (with whether it is a
//! heading, which costs an entry), the lines of a fenced block anywhere
//! (its fence lines included) `Inside`, and HTML blocks, indented code and
//! everything not proven `Unknown`, which Markdown shows as plain text.
//!
//! The machine is 8 bytes. The index stores it canonical: without whether a
//! paragraph is open and whether the line before was blank, which most lines
//! change and which the line before decides (see [`FenceMachine::resolved`]),
//! but with how its line is labelled when that is not the state's own label
//! (a closing fence line belongs to its block).
mod step;

use super::fence_line::{LineClass, Tail};
use super::{FenceChar, FenceState};

/// Containers the machine tracks; deeper nesting makes it unsure.
pub(crate) const MAX_DEPTH: usize = 4;

/// The stack level of a block quote; an item's level is its width.
const QUOTE: u8 = 1;

/// How a line is labelled, besides by the state after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Own {
    /// By the state after it.
    After,
    /// By the state before it: a closing fence line, the line that ends a
    /// raw HTML block.
    Before,
    /// A heading in a container.
    Heading,
    /// A fence line that opens a block (an entry, even where the state
    /// after it is the state before it).
    Opener,
}

/// Whether a paragraph is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Para {
    No,
    Yes,
    /// It may be (a line of `=` or `-` may have been an underline, a table
    /// may have started).
    Maybe,
    /// Not known: the line before was not read.
    Unknown,
}

/// The line before was needed to step this line and is not known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NeedsContext;

/// The leaf block open in the innermost container.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaf {
    None,
    Fence(FenceChar, u16),
    Html(u8),
    Indented,
}

impl Leaf {
    /// The leaf as the packed machine holds it: its code and fence length.
    const fn encoded(self) -> (u8, u16) {
        match self {
            Self::None => (LEAF_NONE, 0),
            Self::Fence(FenceChar::Backtick, length) => (LEAF_BACKTICKS, length),
            Self::Fence(FenceChar::Tilde, length) => (LEAF_TILDES, length),
            Self::Html(kind) => (LEAF_HTML + kind, 0),
            Self::Indented => (LEAF_INDENTED, 0),
        }
    }
}

/// The machine, unpacked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Open(Open),
    Unsure { para: Para, html7: bool },
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Open {
    stack: Stack,
    leaf: Leaf,
    /// An empty item was just opened: a blank line ends it.
    fresh: bool,
    /// A table may be open (its rows are not a paragraph).
    table: bool,
    para: Para,
    /// `None` when not known.
    after_blank: Option<bool>,
}

impl Open {
    const START: Self = Self {
        stack: Stack::EMPTY,
        leaf: Leaf::None,
        fresh: false,
        table: false,
        para: Para::No,
        after_blank: Some(true),
    };

    /// The flags of the state, besides its line's label.
    const fn flags(&self) -> u8 {
        let mut flags = (self.para as u8) << PARA_SHIFT;
        if self.fresh {
            flags |= FRESH;
        }
        if self.table {
            flags |= TABLE;
        }
        flags
            | match self.after_blank {
                Some(true) => AFTER_BLANK,
                Some(false) => 0,
                None => BLANK_UNKNOWN,
            }
    }
}

/// The open containers, innermost last: one byte each in one word, so that
/// they are copied, cut and compared in registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stack {
    bits: u32,
    depth: u8,
}

impl Stack {
    const EMPTY: Self = Self { bits: 0, depth: 0 };

    /// Levels are never zero, and the bytes past the depth are.
    const fn from_bits(bits: u32) -> Self {
        Self {
            bits,
            depth: (32 - bits.leading_zeros()).div_ceil(8) as u8,
        }
    }

    fn depth(self) -> usize {
        usize::from(self.depth)
    }

    fn is_empty(self) -> bool {
        self.depth == 0
    }

    fn level(self, index: usize) -> u8 {
        (self.bits >> (index * 8)) as u8
    }

    /// The outermost `depth` containers.
    fn truncated(self, depth: usize) -> Self {
        if depth >= self.depth() {
            return self;
        }
        Self {
            bits: self.bits & ((1 << (depth * 8)) - 1),
            depth: depth as u8,
        }
    }

    /// One more container inside; `None` past [`MAX_DEPTH`].
    fn pushed(self, level: u8) -> Option<Self> {
        (self.depth() < MAX_DEPTH).then(|| Self {
            bits: self.bits | u32::from(level) << (self.depth() * 8),
            depth: self.depth + 1,
        })
    }

    fn position(self, level: u8) -> Option<usize> {
        (0..self.depth()).find(|&index| self.level(index) == level)
    }
}

/// Fence state between two lines, 8 bytes; see the module documentation.
/// One word, so that it is built, compared and stored in registers: the
/// container levels in the low four bytes (the first in the lowest), then
/// the leaf, the fence length and the flags.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct FenceMachine {
    bits: u64,
}

const LEAF_SHIFT: u32 = 32;
const LENGTH_SHIFT: u32 = 40;
const FLAGS_SHIFT: u32 = 56;

// `leaf` values.
const LEAF_NONE: u8 = 0;
const LEAF_BACKTICKS: u8 = 1;
const LEAF_TILDES: u8 = 2;
/// HTML block kinds 1 to 7 are `LEAF_HTML + kind`.
const LEAF_HTML: u8 = 2;
const LEAF_INDENTED: u8 = 10;
const LEAF_UNSURE: u8 = 11;
const LEAF_UNSURE_HTML: u8 = 12;
const LEAF_LOST: u8 = 13;

// `flags` bits. Stored: fresh, table, own. Not stored: para, after_blank.
const FRESH: u8 = 1;
const TABLE: u8 = 2;
const OWN_SHIFT: u8 = 2;
const OWN_MASK: u8 = 0b11 << OWN_SHIFT;
const PARA_SHIFT: u8 = 4;
const PARA_MASK: u8 = 0b11 << PARA_SHIFT;
const AFTER_BLANK: u8 = 64;
const BLANK_UNKNOWN: u8 = 128;
const STORED: u8 = FRESH | TABLE | OWN_MASK;

impl Default for FenceMachine {
    fn default() -> Self {
        Self::START
    }
}

impl std::fmt::Debug for FenceMachine {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{:?} {:?}", self.unpack(), self.own())
    }
}

impl FenceMachine {
    /// The machine at the start of a document.
    pub(crate) const START: Self = Self::pack(State::Open(Open::START), Own::After);

    const fn from_parts(stack: u32, leaf: u8, fence_len: u16, flags: u8) -> Self {
        Self {
            bits: stack as u64
                | (leaf as u64) << LEAF_SHIFT
                | (fence_len as u64) << LENGTH_SHIFT
                | (flags as u64) << FLAGS_SHIFT,
        }
    }

    const fn stack_bits(self) -> u32 {
        self.bits as u32
    }

    const fn leaf(self) -> u8 {
        (self.bits >> LEAF_SHIFT) as u8
    }

    const fn fence_len(self) -> u16 {
        (self.bits >> LENGTH_SHIFT) as u16
    }

    const fn flags(self) -> u8 {
        (self.bits >> FLAGS_SHIFT) as u8
    }

    const fn with_flags(self, flags: u8) -> Self {
        Self {
            bits: (self.bits & !(0xff << FLAGS_SHIFT)) | (flags as u64) << FLAGS_SHIFT,
        }
    }

    const fn pack(state: State, own: Own) -> Self {
        let own = (own as u8) << OWN_SHIFT;
        match state {
            State::Open(open) => {
                let (leaf, fence_len) = open.leaf.encoded();
                Self::from_parts(open.stack.bits, leaf, fence_len, own | open.flags())
            }
            State::Unsure { para, html7 } => Self::from_parts(
                0,
                if html7 { LEAF_UNSURE_HTML } else { LEAF_UNSURE },
                0,
                own | ((para as u8) << PARA_SHIFT),
            ),
            State::Lost => Self::from_parts(0, LEAF_LOST, 0, own),
        }
    }

    fn unpack(self) -> State {
        let flags = self.flags();
        let para = match (flags & PARA_MASK) >> PARA_SHIFT {
            0 => Para::No,
            1 => Para::Yes,
            2 => Para::Maybe,
            _ => Para::Unknown,
        };
        let leaf = match self.leaf() {
            LEAF_NONE => Leaf::None,
            LEAF_BACKTICKS => Leaf::Fence(FenceChar::Backtick, self.fence_len()),
            LEAF_TILDES => Leaf::Fence(FenceChar::Tilde, self.fence_len()),
            LEAF_INDENTED => Leaf::Indented,
            LEAF_UNSURE => return State::Unsure { para, html7: false },
            LEAF_UNSURE_HTML => return State::Unsure { para, html7: true },
            LEAF_LOST => return State::Lost,
            kind => Leaf::Html(kind - LEAF_HTML),
        };
        let after_blank = if flags & BLANK_UNKNOWN != 0 {
            None
        } else {
            Some(flags & AFTER_BLANK != 0)
        };
        State::Open(Open {
            stack: Stack::from_bits(self.stack_bits()),
            leaf,
            fresh: flags & FRESH != 0,
            table: flags & TABLE != 0,
            para,
            after_blank,
        })
    }

    fn own(self) -> Own {
        match (self.flags() & OWN_MASK) >> OWN_SHIFT {
            0 => Own::After,
            1 => Own::Before,
            2 => Own::Heading,
            _ => Own::Opener,
        }
    }

    /// The fence state of a line labelled by this machine (see
    /// [`Self::line_state`]).
    #[must_use]
    pub(crate) fn state(self) -> FenceState {
        let State::Open(open) = self.unpack() else {
            return FenceState::Unknown;
        };
        match open.leaf {
            Leaf::Fence(marker, length) => FenceState::Inside {
                marker,
                length: usize::from(length),
            },
            Leaf::None if open.stack.is_empty() => FenceState::Outside,
            Leaf::None => FenceState::Contained {
                heading: self.own() == Own::Heading,
            },
            // Indented code and HTML are not Markdown.
            Leaf::Html(_) | Leaf::Indented => FenceState::Unknown,
        }
    }

    /// The machine that labels a line that took the machine from `before`
    /// to `after` (both as stored or exact).
    #[must_use]
    pub(crate) fn line_state(before: Self, after: Self) -> Self {
        match after.own() {
            Own::Before => before.following(),
            _ => after,
        }
    }

    /// The machine as the index stores it (see the module documentation).
    #[must_use]
    pub(crate) fn stored(self) -> Self {
        self.with_flags(self.flags() & STORED)
    }

    /// The state entering the next line, for comparing with a stored one:
    /// neither how this line was labelled nor the unstored flags.
    #[must_use]
    pub(crate) fn canonical(self) -> Self {
        self.with_flags(self.flags() & (FRESH | TABLE))
    }

    /// The machine entering the next line: this one without its line's
    /// label.
    #[must_use]
    pub(crate) fn following(self) -> Self {
        self.with_flags(self.flags() & !OWN_MASK)
    }

    /// This stored state, with the unstored flags not known: stepping a line
    /// that needs them fails with [`NeedsContext`].
    #[must_use]
    pub(crate) fn without_context(self) -> Self {
        let state = match self.following().unpack() {
            State::Open(open) => State::Open(Open {
                para: Para::Unknown,
                after_blank: None,
                ..open
            }),
            State::Unsure { html7, .. } => State::Unsure {
                para: Para::Unknown,
                html7,
            },
            State::Lost => State::Lost,
        };
        Self::pack(state, Own::After)
    }

    /// Whether the unstored flags are known.
    #[must_use]
    pub(crate) fn has_context(self) -> bool {
        match self.unpack() {
            State::Open(open) => open.para != Para::Unknown && open.after_blank.is_some(),
            State::Unsure { para, .. } => para != Para::Unknown,
            State::Lost => true,
        }
    }

    /// The exact machine entering the line after `previous`, given the
    /// stored states before (`before`) and after (`after`) it: the unstored
    /// flags follow from the line itself in all but a few cases, which the
    /// stored state after it settles. Where they still differ, a paragraph
    /// is taken as maybe open, which only ever makes the machine unsure.
    #[must_use]
    pub(crate) fn resolved(before: Self, previous: &LineClass, after: Self) -> Self {
        let target = after.canonical();
        let mut candidates = [Para::No, Para::Yes, Para::Maybe]
            .into_iter()
            .flat_map(|para| [false, true].map(|after_blank| (para, after_blank)))
            .filter_map(|(para, after_blank)| {
                let mut machine = before.with_context(para, after_blank);
                machine.try_advance(previous).ok()?;
                (machine.canonical() == target).then(|| machine.following())
            });
        let first = candidates.next();
        match first {
            Some(exact) if candidates.all(|other| other == exact) => exact,
            _ => after.with_context(Para::Maybe, previous.blank()),
        }
    }

    fn with_context(self, para: Para, after_blank: bool) -> Self {
        let state = match self.following().unpack() {
            State::Open(open) => State::Open(Open {
                para,
                after_blank: Some(after_blank),
                ..open
            }),
            State::Unsure { html7, .. } => State::Unsure { para, html7 },
            State::Lost => State::Lost,
        };
        Self::pack(state, Own::After)
    }

    /// The stored state of the entry a line that took a machine whose stored
    /// state was `before` to this one produces, if it produces one.
    #[must_use]
    pub(crate) fn new_entry(self, before: Self) -> Option<Self> {
        (self.canonical() != before.canonical() || self.own() != Own::After).then(|| self.stored())
    }

    /// Whether a line whose start is `start` (all that was read of it, which
    /// decided its class) leaves this machine as it would whatever the flags
    /// the entries leave out: text at the top level, a line that cannot
    /// close a top-level fenced block, anything once lost.
    #[must_use]
    pub(crate) fn decided_by_start(self, start: &LineClass) -> bool {
        match self.unpack() {
            State::Lost => true,
            State::Open(open) if open.stack.is_empty() && !open.fresh && !open.table => {
                match open.leaf {
                    Leaf::None => start.is_plain() && !start.blank(),
                    Leaf::Fence(..) => start.top_level_fence().is_none(),
                    Leaf::Html(_) | Leaf::Indented => false,
                }
            }
            State::Open(_) | State::Unsure { .. } => false,
        }
    }

    /// The HTML end markers the next line must be read for: those of the
    /// raw HTML block open, if one is (a mask for the line scanner).
    #[must_use]
    pub(crate) fn html_ends_wanted(self) -> u8 {
        match self.leaf() {
            kind @ 3..=7 => 1 << (kind - LEAF_HTML),
            _ => 0,
        }
    }

    /// Applies one line and returns the machine that labels it (see
    /// [`Self::line_state`]). A step that needs flags this machine does not
    /// know loses the state; scans always know them.
    pub(crate) fn advance(&mut self, line: &LineClass) -> Self {
        self.try_advance(line).unwrap_or_else(|NeedsContext| {
            *self = Self::pack(State::Lost, Own::After);
            *self
        })
    }

    /// [`Self::advance`], failing (with the machine unchanged) where the
    /// step needs flags this machine does not know.
    pub(crate) fn try_advance(&mut self, line: &LineClass) -> Result<Self, NeedsContext> {
        let before = *self;
        let (state, own) = if line.lone_cr() {
            (State::Lost, Own::After)
        } else {
            step::step(before.following().unpack(), line)?
        };
        let after = Self::pack(state, own);
        *self = after;
        Ok(Self::line_state(before, after))
    }

    /// Applies `line` (the classification of document line `line_index`) and
    /// returns the index entry it produces, if the stored state changes there
    /// or the line is labelled otherwise than by it.
    #[inline(always)]
    pub(crate) fn entry_for_line(
        &mut self,
        line_index: usize,
        line: &LineClass,
    ) -> Option<super::FenceEntry> {
        if self.skips(line) {
            return None;
        }
        self.entry_after(line_index, line)
    }

    /// [`Self::entry_for_line`], failing (with the machine unchanged) where
    /// the step needs flags this machine does not know.
    pub(crate) fn try_entry_for_line(
        &mut self,
        line_index: usize,
        line: &LineClass,
    ) -> Result<Option<super::FenceEntry>, NeedsContext> {
        if self.skips(line) {
            return Ok(None);
        }
        let before = *self;
        let mut probe = before;
        probe.try_advance(line)?;
        Ok(self.entry_after(line_index, line))
    }

    /// The lines that change nothing stored, decided without a full step:
    /// plain text or a blank line at the top level, any line but a possible
    /// closer in a top-level fenced block, anything once lost.
    #[inline(always)]
    fn skips(&mut self, line: &LineClass) -> bool {
        const OUTSIDE: u8 = LEAF_NONE;
        if line.lone_cr() {
            return false;
        }
        if self.stack_bits() != 0 {
            return match self.skips_in_containers(line) {
                Some(flags) => {
                    *self = self.with_flags(flags);
                    true
                }
                None => false,
            };
        }
        match self.leaf() {
            OUTSIDE if self.flags() & (FRESH | TABLE) == 0 && line.is_plain() => {
                let (para, after_blank) = if line.blank() {
                    (Para::No, AFTER_BLANK)
                } else {
                    (Para::Yes, 0)
                };
                *self = self.with_flags(((para as u8) << PARA_SHIFT) | after_blank);
                true
            }
            LEAF_BACKTICKS | LEAF_TILDES if line.top_level_fence().is_none() => {
                // Only a top-level fence line can close the block.
                *self = self.with_flags((Para::No as u8) << PARA_SHIFT);
                true
            }
            LEAF_LOST => true,
            _ => false,
        }
    }

    /// The commonest lines in containers, which change nothing stored: a
    /// blank line, and a paragraph line indented into every open container
    /// (less than four columns past the innermost content). Any line with a
    /// marker, any container that is a block quote after a blank line, and
    /// an open leaf block, empty item or table take the full step.
    #[inline(never)]
    fn skips_in_containers(self, line: &LineClass) -> Option<u8> {
        let stack = Stack::from_bits(self.stack_bits());
        let has_quote = stack.position(QUOTE).is_some();
        if !self.may_skip_in(has_quote, line) {
            return None;
        }
        if line.blank() {
            return Some(((Para::No as u8) << PARA_SHIFT) | AFTER_BLANK);
        }
        let text = line.tail() == Tail::Text && !line.underline() && !line.delimiter_row();
        (!has_quote && text && indented_into(stack, line.tail_col()))
            .then_some((Para::Yes as u8) << PARA_SHIFT)
    }

    /// No leaf block, empty item or table is open, the line has no marker,
    /// and no quote may end at it.
    fn may_skip_in(self, has_quote: bool, line: &LineClass) -> bool {
        let quotes_may_end = has_quote && self.flags() & (AFTER_BLANK | BLANK_UNKNOWN) != 0;
        self.leaf() == LEAF_NONE
            && self.flags() & (FRESH | TABLE) == 0
            && !line.overflow()
            && line.marks().is_empty()
            && !quotes_may_end
    }

    /// [`Self::entry_for_line`] for a line that may change the state, kept
    /// out of line so the scan's loop over ordinary lines stays small.
    #[inline(never)]
    fn entry_after(&mut self, line_index: usize, line: &LineClass) -> Option<super::FenceEntry> {
        let before = *self;
        let own = self.advance(line);
        let after = self.new_entry(before)?;
        Some(super::FenceEntry {
            line: line_index,
            own: own.stored(),
            after,
        })
    }
}

/// Whether text at column `col` continues every item of `stack` (no quote):
/// at or past the innermost content, less than four columns past it.
fn indented_into(stack: Stack, col: u8) -> bool {
    let content: u32 = (0..stack.depth())
        .map(|index| u32::from(stack.level(index)))
        .sum();
    let col = u32::from(col);
    col >= content && col - content < 4
}
