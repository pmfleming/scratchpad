//! One line through the machine: CommonMark's block algorithm, as far as
//! the machine follows it (see the module documentation of
//! `fence_machine`).
use super::{Leaf, NeedsContext, Open, Own, Para, QUOTE, Stack, State};
use crate::app::domain::markdown::fence_line::{LineClass, Mark, Tail};

/// The state after a line, and how the line is labelled.
type Step = Result<(State, Own), NeedsContext>;

/// One line read in `state`.
#[inline]
pub(super) fn step(state: State, line: &LineClass) -> Step {
    match state {
        State::Open(open) => step_open(open, line),
        State::Unsure { para, html7 } => unsure(para, html7, line),
        State::Lost => Ok(after(State::Lost)),
    }
}

#[inline]
fn after(state: State) -> (State, Own) {
    (state, Own::After)
}

/// An open state of the containers `stack`.
#[inline]
fn state_of(stack: Stack, leaf: Leaf, para: Para) -> State {
    State::Open(Open {
        stack,
        leaf,
        fresh: false,
        table: false,
        para,
        after_blank: Some(false),
    })
}

const UNSURE: State = State::Unsure {
    para: Para::Maybe,
    html7: false,
};

#[inline]
fn known(para: Para) -> Result<Para, NeedsContext> {
    if para == Para::Unknown {
        Err(NeedsContext)
    } else {
        Ok(para)
    }
}

/// Where the line's markers stand against the open containers.
struct Cursor<'a> {
    line: &'a LineClass,
    /// The content column reached.
    cur: i32,
    /// Markers used.
    used: usize,
}

impl Cursor<'_> {
    #[inline]
    fn marks(&self) -> &[Mark] {
        self.line.marks()
    }

    #[inline]
    fn next_mark(&self) -> Option<Mark> {
        self.marks().get(self.used).copied()
    }

    /// Column of the next marker, or of the tail.
    #[inline]
    fn next_col(&self) -> i32 {
        self.next_mark()
            .map_or(i32::from(self.line.tail_col()), |mark| {
                i32::from(mark.col())
            })
    }

    /// Nothing but blanks is left.
    #[inline]
    fn rest_blank(&self) -> bool {
        self.used >= self.marks().len() && self.line.tail() == Tail::Blank
    }

    /// Whether the rest is indented four or more columns past the content
    /// reached: indented code, or a paragraph's continuation.
    #[inline]
    fn indented(&self) -> bool {
        self.next_col() - self.cur >= 4
    }

    /// Whether the line continues a container of `level` (a quote, or an
    /// item that wide); `last_fresh`: it is an empty item just opened, which
    /// a blank line ends.
    #[inline]
    fn continues(&mut self, level: u8, last_fresh: bool) -> bool {
        if level == QUOTE {
            let Some(mark) = self.next_mark() else {
                return false;
            };
            if mark.is_item() || i32::from(mark.col()) - self.cur > 3 {
                return false;
            }
            self.cur = i32::from(mark.content());
            self.used += 1;
            return true;
        }
        if self.rest_blank() {
            return !last_fresh;
        }
        if self.next_col() - self.cur < i32::from(level) {
            return false;
        }
        self.cur += i32::from(level);
        true
    }
}

/// Matches the line's markers against `open`'s containers: how many it
/// continues, and where the line stands after them.
fn continued<'a>(open: &Open, line: &'a LineClass) -> (usize, Cursor<'a>) {
    let mut cursor = Cursor {
        line,
        cur: 0,
        used: 0,
    };
    let depth = open.stack.depth();
    let matched = (0..depth)
        .take_while(|&index| {
            let last_fresh = open.fresh && index + 1 == depth;
            cursor.continues(open.stack.level(index), last_fresh)
        })
        .count();
    (matched, cursor)
}

#[inline]
fn step_open(open: Open, line: &LineClass) -> Step {
    let open = quotes_after_blank(open)?;
    let (matched, mut cursor) = continued(&open, line);
    let all = matched == open.stack.depth();
    let mut para = if open.table { Para::Maybe } else { open.para };
    if open.leaf != Leaf::None {
        if all && let Some(result) = continue_leaf(&open, &cursor) {
            return Ok(result);
        }
        // The leaf ends here (indented code at a less indented line).
        para = Para::No;
    }
    if cursor.rest_blank() {
        return Ok(after(blank_rest(&open, matched, line)));
    }
    if line.overflow() {
        return Ok(after(UNSURE));
    }
    if cursor.indented() {
        return indented_rest(open.stack, matched, para);
    }
    new_blocks(&open, matched, &mut cursor, para)
}

/// A blank line ends every block quote: here, on the line after it, so that
/// quotes separated by blank lines keep one stored state.
#[inline]
fn quotes_after_blank(mut open: Open) -> Result<Open, NeedsContext> {
    if let Some(quote) = open.stack.position(QUOTE)
        && open.after_blank.ok_or(NeedsContext)?
    {
        open.stack = open.stack.truncated(quote);
        open.fresh = false;
    }
    Ok(open)
}

/// The rest of the line is blank: a blank line keeps the containers (the
/// next line decides), blanks after new markers close what they did not
/// continue.
#[inline]
fn blank_rest(open: &Open, matched: usize, line: &LineClass) -> State {
    let kept = if line.blank() && !open.fresh {
        open.stack
    } else {
        open.stack.truncated(matched)
    };
    match state_of(kept, Leaf::None, Para::No) {
        State::Open(mut open) => {
            open.after_blank = Some(line.blank());
            State::Open(open)
        }
        other => other,
    }
}

/// Text four or more columns past the containers it continued: a paragraph
/// goes on, else indented code starts.
fn indented_rest(levels: Stack, matched: usize, para: Para) -> Step {
    Ok(after(match known(para)? {
        Para::Yes => state_of(levels, Leaf::None, Para::Yes),
        Para::No => state_of(levels.truncated(matched), Leaf::Indented, Para::No),
        _ => UNSURE,
    }))
}

/// The open leaf block, continued by a line that matched every container:
/// `None` when the line ends it and is read as a new block.
#[inline]
fn continue_leaf(open: &Open, cursor: &Cursor<'_>) -> Option<(State, Own)> {
    let same = (state_of(open.stack, open.leaf, Para::No), Own::After);
    let ends = match open.leaf {
        Leaf::Fence(marker, length) => closes_fence(cursor, marker, length).then_some(Own::Before),
        Leaf::Html(kind) => ends_html(cursor, kind),
        Leaf::Indented => return (cursor.rest_blank() || cursor.indented()).then_some(same),
        Leaf::None => return None,
    };
    Some(ends.map_or(same, |own| {
        (state_of(open.stack, Leaf::None, Para::No), own)
    }))
}

/// A closing fence: no marker left, at most three columns in, the same
/// character, at least as long, nothing after it.
#[inline]
fn closes_fence(cursor: &Cursor<'_>, marker: super::FenceChar, length: u16) -> bool {
    let line = cursor.line;
    cursor.used >= cursor.marks().len()
        && i32::from(line.tail_col()) - cursor.cur <= 3
        && line
            .fence()
            .is_some_and(|fence| fence.closes(marker, usize::from(length)))
}

/// Whether an HTML block of `kind` ends here, and how the line is labelled
/// then: kinds 6 and 7 at a blank line (which is not part of them), the
/// raw kinds at a line holding their end marker (which is).
#[inline]
fn ends_html(cursor: &Cursor<'_>, kind: u8) -> Option<Own> {
    if kind >= 6 {
        cursor.rest_blank().then_some(Own::After)
    } else {
        cursor.line.ends_html(kind).then_some(Own::Before)
    }
}

/// The containers the line's markers have opened so far.
struct Opening {
    stack: Stack,
    /// No marker has been read yet.
    first: bool,
    /// The last marker is an empty item.
    fresh: bool,
    para: Para,
}

impl Opening {
    /// The containers once the line's first new block closes those the
    /// line did not continue.
    fn closed(&self, matched: usize) -> Stack {
        if self.first {
            self.stack.truncated(matched)
        } else {
            self.stack
        }
    }
}

/// The line's new containers and the block after them.
#[inline]
fn new_blocks(open: &Open, matched: usize, cursor: &mut Cursor<'_>, para: Para) -> Step {
    let mut opening = Opening {
        stack: open.stack,
        first: true,
        fresh: false,
        para,
    };
    while let Some(mark) = cursor.next_mark() {
        if let Some(result) = open_mark(open, matched, cursor, &mut opening, mark)? {
            return Ok(result);
        }
    }
    tail_block(open, matched, cursor, &opening)
}

/// Opens the container of `mark`, unless the line ends there: `Some` with
/// the result then.
#[inline]
fn open_mark(
    open: &Open,
    matched: usize,
    cursor: &mut Cursor<'_>,
    opening: &mut Opening,
    mark: Mark,
) -> Result<Option<(State, Own)>, NeedsContext> {
    if i32::from(mark.col()) - cursor.cur >= 4 {
        let stack = opening.closed(matched);
        return Ok(Some((
            state_of(stack, Leaf::Indented, Para::No),
            Own::After,
        )));
    }
    let level = if mark.is_item() {
        let all = matched == open.stack.depth();
        if opening.first && all && !mark.interrupts() {
            // An item that cannot interrupt the open paragraph.
            if let Some(state) = paragraph_goes_on(open.stack, opening.para, mark)? {
                return Ok(Some((state, Own::After)));
            }
        }
        let width = i32::from(mark.content()) - cursor.cur;
        u8::try_from(width).unwrap_or(u8::MAX).max(2)
    } else {
        QUOTE
    };
    let Some(pushed) = opening.closed(matched).pushed(level) else {
        // Deeper than tracked.
        return Ok(Some((UNSURE, Own::After)));
    };
    opening.stack = pushed;
    cursor.cur = i32::from(mark.content());
    cursor.used += 1;
    opening.first = false;
    opening.para = Para::No;
    opening.fresh = mark.is_item() && mark.is_empty();
    Ok(None)
}

/// A list marker that cannot interrupt a paragraph: with one open, the line
/// is its text (`Some`); with one that may be open, it cannot be told.
fn paragraph_goes_on(levels: Stack, para: Para, mark: Mark) -> Result<Option<State>, NeedsContext> {
    Ok(match known(para)? {
        Para::Yes => {
            let para = if mark.may_be_underline() {
                Para::Maybe
            } else {
                Para::Yes
            };
            Some(state_of(levels, Leaf::None, para))
        }
        Para::Maybe => Some(UNSURE),
        _ => None,
    })
}

/// The block after the line's markers.
#[inline]
fn tail_block(open: &Open, matched: usize, cursor: &Cursor<'_>, opening: &Opening) -> Step {
    let line = cursor.line;
    if line.tail() == Tail::Blank {
        let state = match state_of(opening.stack, Leaf::None, Para::No) {
            State::Open(mut open) => {
                open.fresh = opening.fresh;
                State::Open(open)
            }
            other => other,
        };
        return Ok(after(state));
    }
    if i32::from(line.tail_col()) - cursor.cur >= 4 {
        return Ok(after(state_of(opening.stack, Leaf::Indented, Para::No)));
    }
    let closed = opening.closed(matched);
    match line.tail() {
        Tail::Fence => Ok(fence_start(closed, line)),
        Tail::Heading => {
            let own = if closed.is_empty() {
                Own::After
            } else {
                Own::Heading
            };
            Ok((state_of(closed, Leaf::None, Para::No), own))
        }
        Tail::Break => Ok(after(state_of(closed, Leaf::None, Para::No))),
        Tail::Html => html_start(open.stack, closed, opening, line),
        Tail::Text | Tail::Blank => text(open, matched, opening, line),
    }
}

fn fence_start(stack: Stack, line: &LineClass) -> (State, Own) {
    let Some(fence) = line.fence() else {
        return after(UNSURE);
    };
    let Ok(length) = u16::try_from(fence.length) else {
        return after(State::Lost);
    };
    (
        state_of(stack, Leaf::Fence(fence.marker, length), Para::No),
        Own::Opener,
    )
}

/// An HTML block start after the line's markers. Kind 7 cannot interrupt a
/// paragraph: where one is open it is text.
fn html_start(levels: Stack, stack: Stack, opening: &Opening, line: &LineClass) -> Step {
    let (kind, closed) = line
        .html()
        .map_or((7, false), |html| (html.kind, html.closed));
    if kind == 7 && opening.first {
        match known(opening.para)? {
            Para::Yes => return Ok(after(state_of(levels, Leaf::None, Para::Yes))),
            Para::Maybe => {
                return Ok(after(State::Unsure {
                    para: Para::Maybe,
                    html7: true,
                }));
            }
            _ => {}
        }
    }
    if kind <= 5 && closed {
        return Ok(after(state_of(stack, Leaf::None, Para::No)));
    }
    if kind <= 5 && stack.position(QUOTE).is_some() {
        return Ok(after(UNSURE));
    }
    Ok(after(state_of(stack, Leaf::Html(kind), Para::No)))
}

/// A text tail. A line of `=` or `--` may be a setext underline: what it
/// leaves open is not tracked.
#[inline]
fn text(open: &Open, matched: usize, opening: &Opening, line: &LineClass) -> Step {
    let levels = open.stack;
    let next = if line.underline() {
        Para::Maybe
    } else {
        Para::Yes
    };
    if !opening.first {
        return Ok(after(state_of(opening.stack, Leaf::None, next)));
    }
    if matched == levels.depth() {
        return continued_text(open, opening.para, line, next);
    }
    Ok(after(match known(opening.para)? {
        Para::Yes => state_of(levels, Leaf::None, next),
        Para::No => state_of(levels.truncated(matched), Leaf::None, next),
        _ => UNSURE,
    }))
}

/// Text in every open container. GFM: after a delimiter row under a
/// paragraph line, the lines are table rows, not a paragraph.
#[inline]
fn continued_text(open: &Open, para: Para, line: &LineClass, next: Para) -> Step {
    let table = open.table || (line.delimiter_row() && known(para)? != Para::No);
    if !table {
        return Ok(after(state_of(open.stack, Leaf::None, next)));
    }
    Ok(after(match state_of(open.stack, Leaf::None, Para::Maybe) {
        State::Open(mut open) => {
            open.table = true;
            State::Open(open)
        }
        other => other,
    }))
}

/// A line read while unsure: it stays unsure until a line that ends every
/// container proves where it stands.
fn unsure(para: Para, html7: bool, line: &LineClass) -> Step {
    let stay = |para, html7| Ok(after(State::Unsure { para, html7 }));
    if line.blank() {
        return stay(Para::No, false);
    }
    if line.overflow() {
        return stay(Para::Maybe, html7);
    }
    if html7 {
        return if line.tail() == Tail::Fence {
            Ok(after(State::Lost))
        } else {
            stay(Para::Maybe, true)
        };
    }
    let first_col = line
        .marks()
        .first()
        .map_or(line.tail_col(), |mark| mark.col());
    if first_col == 0 {
        return unsure_at_left_edge(para, line);
    }
    if line.marks().is_empty() && first_col <= 3 {
        return Ok(unsure_block_start(line));
    }
    stay(Para::Maybe, false)
}

/// A line at the left edge while unsure: after a blank line, or as a block
/// start that cannot continue a paragraph, it ends every container.
fn unsure_at_left_edge(para: Para, line: &LineClass) -> Step {
    let restart = || step_open(Open::START, line);
    if known(para)? == Para::No {
        return restart();
    }
    let ends_containers = match line.marks().first() {
        None => match line.tail() {
            Tail::Html => line.html().is_some_and(|html| html.kind != 7),
            tail => matches!(tail, Tail::Fence | Tail::Heading | Tail::Break),
        },
        Some(mark) => mark.is_item() && mark.interrupts(),
    };
    if ends_containers {
        return restart();
    }
    let html7 = line.marks().is_empty() && line.tail() == Tail::Html;
    Ok(after(State::Unsure {
        para: Para::Maybe,
        html7,
    }))
}

/// A block start one to three columns in while unsure: a fence or raw HTML
/// could be top-level or in a container, which decides the rest.
fn unsure_block_start(line: &LineClass) -> (State, Own) {
    let state = match line.tail() {
        Tail::Html if line.html().is_some_and(|html| html.kind >= 6) => State::Unsure {
            para: Para::Maybe,
            html7: true,
        },
        Tail::Fence | Tail::Html => State::Lost,
        _ => UNSURE,
    };
    after(state)
}
