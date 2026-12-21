//! Single-line classifiers for ATX headings and code fences.

/// The character a code fence is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FenceChar {
    Backtick,
    Tilde,
}

impl FenceChar {
    #[cfg(test)]
    #[must_use]
    pub(crate) const fn as_char(self) -> char {
        match self {
            Self::Backtick => '`',
            Self::Tilde => '~',
        }
    }

    pub(super) const fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            b'`' => Some(Self::Backtick),
            b'~' => Some(Self::Tilde),
            _ => None,
        }
    }
}

/// A line that is a code fence line (CommonMark): up to three spaces of
/// indentation, then a run of at least three backticks or three tildes.
///
/// Every fence line can open a fence. It can close an open fence of the same
/// character whose opening run is no longer than `length` only when nothing
/// but spaces or tabs follows the run (`can_close`). A backtick line whose
/// info string contains a backtick is not a fence line at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FenceMarker {
    pub(crate) marker: FenceChar,
    /// Length of the run of fence characters.
    pub(crate) length: usize,
    /// Nothing but spaces or tabs follows the run.
    pub(crate) can_close: bool,
}

impl FenceMarker {
    /// True when this line closes a fence opened with `marker` and a run of
    /// `open_length` characters.
    #[must_use]
    pub(crate) fn closes(&self, marker: FenceChar, open_length: usize) -> bool {
        self.can_close && self.marker == marker && self.length >= open_length
    }
}

/// The ATX heading level (1 to 6) of `line`, if it is one: up to three spaces
/// of indentation, one to six `#`, then a space, a tab or the end of the line.
/// A trailing line ending (`\n`, `\r\n`) is ignored.
#[must_use]
pub(crate) fn heading_level(line: &str) -> Option<u8> {
    let bytes = super::line_content(line).as_bytes();
    let indent = bytes.iter().take_while(|byte| **byte == b' ').count();
    if indent > 3 {
        return None;
    }
    let after_indent = bytes.get(indent..).unwrap_or_default();
    let hashes = after_indent
        .iter()
        .take_while(|byte| **byte == b'#')
        .count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    match after_indent.get(hashes) {
        None | Some(b' ' | b'\t') => u8::try_from(hashes).ok(),
        Some(_) => None,
    }
}

/// The fence marker of `line`, if it is a code fence line. See
/// [`FenceMarker`]. A trailing line ending is ignored.
#[cfg(test)]
#[must_use]
pub(crate) fn fence_marker(line: &str) -> Option<FenceMarker> {
    line_class(line).top_level_fence()
}

/// The classification of `line` for the fence state machine. A trailing line
/// ending is ignored.
#[cfg(test)]
#[must_use]
pub(crate) fn line_class(line: &str) -> super::fence_line::LineClass {
    let ends = super::fence_line::ALL_HTML_ENDS;
    let mut scanner = super::FenceLineScanner::wanting(ends);
    let _ = scanner.feed(super::line_content(line).as_bytes(), |_| {
        std::ops::ControlFlow::Continue(ends)
    });
    scanner.finish_line()
}
