//! The fence state machine: classified lines in, the fenced code blocks of
//! the document's top level out, and `Unknown` wherever that cannot be
//! established.
//!
//! The scanner sees each line on its own, while whether a line is a fence
//! line can depend on the container block (list item, block quote) or HTML
//! block it is in. This machine does not parse those blocks. It tracks only
//! what it can prove, and is conservative everywhere else:
//!
//! - **Top level.** Before any container or HTML block, and once one has
//!   provably ended, fence lines open and close top-level blocks as usual.
//! - **Containers.** A block quote or list item marker line starts a region
//!   in which a container may be open (`Container`): its lines are
//!   `Unknown`. Inside it, a fence line at column 0 is always at the top
//!   level (a container's content is indented, and a fence line is never a
//!   lazy continuation), so it opens a top-level block. A fence line
//!   indented at least to the content column of a list item known to be
//!   open, and at most three columns past it, opens a block inside that item
//!   (`ContainedFence`), closed by a matching fence line indented as far, or
//!   by any less indented line (which ends the item). Any other fence line
//!   indented one to three columns could be a top-level fence or a contained
//!   one: from it on, the state is lost.
//! - **Leaving a container.** A non-blank line at column 0 right after a
//!   blank line ends every container (it is neither indented content nor a
//!   lazy continuation), and so does any line at column 0 after a contained
//!   fenced block (nothing continues fenced code lazily). Such a line is read
//!   at the top level again.
//! - **HTML blocks.** A line starting with `<` may start an HTML block, whose
//!   lines are not Markdown: until the next blank line the state is
//!   `Unknown`, and a fence line or container marker in it loses the state.
//!   A raw HTML block (`<pre>`, `<script>`, a comment that does not end on its
//!   first line, ...) ends at a marker this scanner does not look for: from
//!   it on, the state is lost.
//! - **Lone carriage returns.** Markdown breaks a line at a lone CR; the
//!   editor does not, so lines would not line up: from a line holding one,
//!   the state is lost.
//!
//! Lost means `Unknown` for the rest of the document: Markdown shows it as
//! plain text. Nothing here guesses.
use super::fence_line::{LineClass, LineStart};
use super::{FenceChar, FenceMarker, FenceState};

/// Fence state between two lines. Eight bytes: fence runs longer than
/// `u32::MAX` lose the state, content columns past 255 are not tracked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FenceMachine {
    #[default]
    Outside,
    /// In a fenced code block at the top level.
    Inside { marker: FenceChar, length: u32 },
    /// A container may be open. `item`: the content column of the list item
    /// known to be open; `after_blank`: the previous line was blank.
    Container { item: Option<u8>, after_blank: bool },
    /// In a fenced code block inside the list item whose content starts at
    /// column `item`.
    ContainedFence {
        item: u8,
        marker: FenceChar,
        length: u32,
    },
    /// In what may be an HTML block that ends at a blank line.
    Html,
    /// The state can no longer be established.
    Lost,
}

impl FenceMachine {
    /// The fence state of a line while the machine is in this state.
    #[must_use]
    pub(crate) fn state(self) -> FenceState {
        match self {
            Self::Outside => FenceState::Outside,
            Self::Inside { marker, length } => FenceState::Inside {
                marker,
                length: length as usize,
            },
            Self::Container { .. } | Self::ContainedFence { .. } | Self::Html | Self::Lost => {
                FenceState::Unknown
            }
        }
    }

    /// Applies one line and returns the state of the line itself: the state
    /// after it, except for a line that closes a top-level block, which
    /// belongs to the block.
    pub(crate) fn advance(&mut self, line: &LineClass) -> Self {
        let before = *self;
        *self = if line.lone_cr {
            Self::Lost
        } else {
            before.next(line)
        };
        Self::line_state(before, *self)
    }

    /// The state of a line that took the machine from `before` to `after`:
    /// `after`, except for a line that closes a top-level block, which
    /// belongs to the block.
    pub(crate) fn line_state(before: Self, after: Self) -> Self {
        if matches!(before, Self::Inside { .. }) && after == Self::Outside {
            before
        } else {
            after
        }
    }

    /// The state as the index stores it. In a container, whether the line
    /// before was blank is left out: it is true exactly when that line is
    /// blank (every non-blank line that enters or stays in a container
    /// clears it, every blank line in one sets it), so blank lines inside a
    /// list or quote change nothing stored. [`Self::resumed`] puts it back.
    #[must_use]
    pub(crate) fn canonical(self) -> Self {
        match self {
            Self::Container { item, .. } => Self::Container {
                item,
                after_blank: false,
            },
            other => other,
        }
    }

    /// The machine entering a line whose stored (canonical) state is this,
    /// given whether the line before it is blank.
    #[must_use]
    pub(crate) fn resumed(self, previous_blank: bool) -> Self {
        match self {
            Self::Container { item, .. } => Self::Container {
                item,
                after_blank: previous_blank,
            },
            other => other,
        }
    }

    /// Whether the stored state needs the line before to resume from (see
    /// [`Self::canonical`]).
    #[must_use]
    pub(crate) fn needs_previous_line(self) -> bool {
        matches!(self, Self::Container { .. })
    }

    fn next(self, line: &LineClass) -> Self {
        match self {
            Self::Outside => top_level(line),
            Self::Inside { marker, length } => {
                let closes = line
                    .top_level_fence()
                    .is_some_and(|fence| fence.closes(marker, length as usize));
                if closes { Self::Outside } else { self }
            }
            Self::Container { item, after_blank } => in_container(line, item, after_blank),
            Self::ContainedFence {
                item,
                marker,
                length,
            } => in_contained_fence(line, item, marker, length),
            Self::Html => in_html(line),
            Self::Lost => Self::Lost,
        }
    }

    /// Applies `line` (the classification of document line `line_index`) and
    /// returns the index entry it produces, if the stored (canonical) state
    /// changes there.
    pub(crate) fn entry_for_line(
        &mut self,
        line_index: usize,
        line: &LineClass,
    ) -> Option<super::FenceEntry> {
        if line.is_inert() && matches!(self, Self::Outside | Self::Inside { .. } | Self::Lost) {
            // Most lines: no fence, no block start, no lone CR.
            return None;
        }
        self.entry_after(line_index, line)
    }

    /// [`Self::entry_for_line`] for a line that may change the state, kept
    /// out of line so the scan's loop over ordinary lines stays small.
    #[inline(never)]
    fn entry_after(&mut self, line_index: usize, line: &LineClass) -> Option<super::FenceEntry> {
        let before = self.canonical();
        let own = self.advance(line).canonical();
        let after = self.canonical();
        (after != before).then_some(super::FenceEntry {
            line: line_index,
            own,
            after,
        })
    }
}

/// A line read at the top level.
fn top_level(line: &LineClass) -> FenceMachine {
    if let Some(fence) = line.top_level_fence() {
        return opened(fence);
    }
    match line.start {
        LineStart::Plain => FenceMachine::Outside,
        _ => entered(line),
    }
}

/// A top-level fenced code block opened by `fence`.
fn opened(fence: FenceMarker) -> FenceMachine {
    u32::try_from(fence.length).map_or(FenceMachine::Lost, |length| FenceMachine::Inside {
        marker: fence.marker,
        length,
    })
}

/// The state after a line that starts a container or an HTML block.
fn entered(line: &LineClass) -> FenceMachine {
    match line.start {
        LineStart::Plain | LineStart::Quote => FenceMachine::Container {
            item: None,
            after_blank: false,
        },
        LineStart::Item {
            content,
            fence: false,
        } => FenceMachine::Container {
            item: content,
            after_blank: false,
        },
        LineStart::Item {
            content: Some(item),
            fence: true,
        } => line
            .item_fence()
            .map_or(FenceMachine::Lost, |fence| contained(item, fence)),
        LineStart::Item { content: None, .. } | LineStart::Html { bounded: false } => {
            FenceMachine::Lost
        }
        LineStart::Html { bounded: true } => FenceMachine::Html,
    }
}

/// A fenced code block opened by `fence` in the item with content column
/// `item`.
fn contained(item: u8, fence: FenceMarker) -> FenceMachine {
    u32::try_from(fence.length).map_or(FenceMachine::Lost, |length| FenceMachine::ContainedFence {
        item,
        marker: fence.marker,
        length,
    })
}

fn in_container(line: &LineClass, item: Option<u8>, after_blank: bool) -> FenceMachine {
    if line.blank {
        return FenceMachine::Container {
            item,
            after_blank: true,
        };
    }
    if line.indent == 0 {
        return at_column_zero(line, after_blank);
    }
    if line.start != LineStart::Plain && !matches!(line.start, LineStart::Html { .. }) {
        return entered(line);
    }
    if let Some(fence) = line.run() {
        return indented_fence(fence, line.indent, item);
    }
    // Text: an item stays known only while its content is indented enough.
    FenceMachine::Container {
        item: item.filter(|column| line.indent >= *column),
        after_blank: false,
    }
}

/// A non-blank line at column 0 while a container may be open.
fn at_column_zero(line: &LineClass, after_blank: bool) -> FenceMachine {
    if let Some(fence) = line.top_level_fence() {
        // Never inside a container, never a lazy continuation.
        return opened(fence);
    }
    if after_blank {
        return top_level(line);
    }
    match line.start {
        // A quote or list marker interrupts a paragraph: a new container.
        LineStart::Quote | LineStart::Item { .. } => entered(line),
        // Possibly a lazy continuation of a paragraph in the container.
        LineStart::Plain | LineStart::Html { .. } => FenceMachine::Container {
            item: None,
            after_blank: false,
        },
    }
}

/// A fence run indented `indent` columns (at least one) while a container
/// may be open.
fn indented_fence(fence: FenceMarker, indent: u8, item: Option<u8>) -> FenceMachine {
    match item {
        Some(column) if indent >= column => {
            if indent - column <= 3 {
                contained(column, fence)
            } else {
                // Indented code in the item.
                FenceMachine::Container {
                    item,
                    after_blank: false,
                }
            }
        }
        // Four or more columns: indented code at the top level, or a fence
        // in some item; never a top-level fence line.
        _ if indent >= 4 => FenceMachine::Container {
            item: None,
            after_blank: false,
        },
        // A top-level fence line or a contained one: cannot tell.
        _ => FenceMachine::Lost,
    }
}

fn in_contained_fence(line: &LineClass, item: u8, marker: FenceChar, length: u32) -> FenceMachine {
    if line.blank || line.indent > item.saturating_add(3) {
        return FenceMachine::ContainedFence {
            item,
            marker,
            length,
        };
    }
    if line.indent >= item {
        let closes = line
            .run()
            .is_some_and(|fence| fence.closes(marker, length as usize));
        return if closes {
            FenceMachine::Container {
                item: Some(item),
                after_blank: false,
            }
        } else {
            FenceMachine::ContainedFence {
                item,
                marker,
                length,
            }
        };
    }
    // Less indented: the item and its fenced block end here.
    if line.indent == 0 {
        top_level(line)
    } else {
        in_container(line, None, false)
    }
}

fn in_html(line: &LineClass) -> FenceMachine {
    if line.blank {
        return FenceMachine::Outside;
    }
    let container = matches!(line.start, LineStart::Quote | LineStart::Item { .. });
    if line.top_level_fence().is_some() || container {
        // A fence or container marker in HTML is text; after ordinary text
        // it is not: cannot tell.
        return FenceMachine::Lost;
    }
    FenceMachine::Html
}
