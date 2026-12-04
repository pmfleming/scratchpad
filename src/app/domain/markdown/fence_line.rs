//! Streaming fence-line classification over text that arrives in pieces, and
//! the open/close state machine that turns fence lines into fence blocks.
//!
//! The scanner keeps O(1) state per line, so a line split across pieces, or a
//! line of any length, costs no buffering. Only the first few bytes of a line
//! decide whether it can be a fence line; the rest of a line that cannot be
//! one is skipped with `memchr`.
use super::{FenceChar, FenceMarker};
use std::ops::ControlFlow;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    /// Reading up to three spaces of indentation.
    #[default]
    Indent,
    /// Reading the run of fence characters.
    Run,
    /// After a run of at least three: the info string or trailing blanks.
    Rest,
    /// A tilde fence line with an info string: it opens but cannot close.
    OpenOnly,
    /// Not a fence line; skip to the end of the line.
    Skip,
}

/// Classifies lines fed as byte pieces. Line breaks are `\n` only, as in the
/// piece tree's line index; a `\r` before it counts as trailing blank space.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FenceLineScanner {
    phase: Phase,
    indent: u8,
    marker: u8,
    run: usize,
    rest_is_blank: bool,
}

impl FenceLineScanner {
    /// Feeds `bytes`. For every `\n`, `on_line` receives the classification of
    /// the line it ends; returning `Break` stops feeding at once (the rest of
    /// `bytes` is ignored and the scanner state is then unspecified). Bytes
    /// after the last `\n` stay pending as the start of the next line.
    pub(crate) fn feed(
        &mut self,
        bytes: &[u8],
        mut on_line: impl FnMut(Option<FenceMarker>) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        let mut index = 0;
        while index < bytes.len() {
            let rest = bytes.get(index..).unwrap_or_default();
            if matches!(self.phase, Phase::Skip | Phase::OpenOnly) {
                let Some(offset) = memchr::memchr(b'\n', rest) else {
                    return ControlFlow::Continue(());
                };
                index += offset + 1;
                on_line(self.finish_line())?;
                continue;
            }
            index += 1;
            match rest.first() {
                Some(b'\n') => on_line(self.finish_line())?,
                Some(byte) => self.push(*byte),
                None => {}
            }
        }
        ControlFlow::Continue(())
    }

    /// Ends the pending line (end of text, or a `\n` seen by the caller) and
    /// returns its classification. The scanner is ready for the next line.
    pub(crate) fn finish_line(&mut self) -> Option<FenceMarker> {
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
            Phase::OpenOnly | Phase::Skip => {}
        }
    }

    fn push_indent(&mut self, byte: u8) {
        match byte {
            b' ' if self.indent < 3 => self.indent += 1,
            b'`' | b'~' => {
                self.marker = byte;
                self.run = 1;
                self.phase = Phase::Run;
            }
            // A fourth space or a tab makes indented code; anything else is text.
            _ => self.phase = Phase::Skip,
        }
    }

    fn push_rest(&mut self, byte: u8) {
        if self.marker == b'`' && byte == b'`' {
            // A backtick fence's info string may not contain a backtick.
            self.phase = Phase::Skip;
        } else if !matches!(byte, b' ' | b'\t' | b'\r') {
            self.rest_is_blank = false;
            if self.marker == b'~' {
                self.phase = Phase::OpenOnly;
            }
        }
    }

    fn result(&self) -> Option<FenceMarker> {
        let marker = FenceChar::from_byte(self.marker)?;
        let can_close = match self.phase {
            Phase::Run if self.run >= 3 => true,
            Phase::Rest => self.rest_is_blank,
            Phase::OpenOnly => false,
            Phase::Indent | Phase::Run | Phase::Skip => return None,
        };
        Some(FenceMarker {
            marker,
            length: self.run,
            can_close,
        })
    }
}

/// Fence block state entering or leaving a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FenceMachine {
    #[default]
    Outside,
    Inside {
        marker: FenceChar,
        length: usize,
    },
}

impl FenceMachine {
    /// Applies one line. Returns `Some(true)` when the line opens a fence,
    /// `Some(false)` when it closes one, `None` when the state is unchanged.
    pub(crate) fn advance(&mut self, line: Option<FenceMarker>) -> Option<bool> {
        let line = line?;
        match *self {
            Self::Outside => {
                *self = Self::Inside {
                    marker: line.marker,
                    length: line.length,
                };
                Some(true)
            }
            Self::Inside { marker, length } if line.closes(marker, length) => {
                *self = Self::Outside;
                Some(false)
            }
            Self::Inside { .. } => None,
        }
    }
}

impl FenceMachine {
    /// Applies `line` (the classification of document line `line_index`) and
    /// returns the index entry it produces, if it opens or closes a fence. A
    /// closing entry carries the marker and length of the fence it closes.
    pub(crate) fn entry_for_line(
        &mut self,
        line_index: usize,
        line: Option<FenceMarker>,
    ) -> Option<super::FenceEntry> {
        let before = *self;
        let opens = self.advance(line)?;
        let fence = if opens { *self } else { before };
        let FenceMachine::Inside { marker, length } = fence else {
            return None;
        };
        Some(super::FenceEntry {
            line: line_index,
            marker,
            length,
            opens,
        })
    }
}
