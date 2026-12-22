//! The starts of HTML blocks (CommonMark's kinds 1 to 7) and the end markers
//! of the raw ones, read byte by byte.
use super::class::{HTML_CLOSED, HTML_KIND};
use super::{FenceLineScanner, Phase, Tail, sat};

/// Where a complete tag stands, after its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TagState {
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

impl TagState {
    /// The state after `byte`; `None` where the line can hold no complete
    /// tag.
    fn next(self, byte: u8) -> Option<Self> {
        match self {
            Self::Between { spaced } => between_attributes(spaced, byte),
            Self::AttrName => in_attribute_name(byte),
            Self::AfterAttrName => after_attribute_name(byte),
            Self::BeforeValue => before_value(byte),
            Self::Unquoted => in_unquoted_value(byte),
            Self::Quoted(quote) if byte == quote => Some(Self::AfterQuoted),
            Self::Quoted(_) => Some(self),
            Self::AfterQuoted if is_blank(byte) => Some(Self::Between { spaced: true }),
            Self::AfterQuoted => tag_end(byte),
            Self::Done => is_blank(byte).then_some(Self::Done),
            Self::Close if is_blank(byte) => Some(Self::Close),
            Self::Slash | Self::Close => (byte == b'>').then_some(Self::Done),
        }
    }
}

fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t')
}

/// `/>` or `>`, which end an open tag.
fn tag_end(byte: u8) -> Option<TagState> {
    if byte == b'>' {
        return Some(TagState::Done);
    }
    (byte == b'/').then_some(TagState::Slash)
}

/// An attribute name may start only after a blank.
fn between_attributes(spaced: bool, byte: u8) -> Option<TagState> {
    if is_blank(byte) {
        Some(TagState::Between { spaced: true })
    } else if spaced && is_attr_start(byte) {
        Some(TagState::AttrName)
    } else {
        tag_end(byte)
    }
}

fn in_attribute_name(byte: u8) -> Option<TagState> {
    match byte {
        _ if is_attr_char(byte) => Some(TagState::AttrName),
        _ if is_blank(byte) => Some(TagState::AfterAttrName),
        b'=' => Some(TagState::BeforeValue),
        _ => tag_end(byte),
    }
}

fn after_attribute_name(byte: u8) -> Option<TagState> {
    match byte {
        _ if is_blank(byte) => Some(TagState::AfterAttrName),
        b'=' => Some(TagState::BeforeValue),
        _ if is_attr_start(byte) => Some(TagState::AttrName),
        _ => tag_end(byte),
    }
}

fn before_value(byte: u8) -> Option<TagState> {
    match byte {
        _ if is_blank(byte) => Some(TagState::BeforeValue),
        b'"' | b'\'' => Some(TagState::Quoted(byte)),
        _ if is_unquoted_char(byte) => Some(TagState::Unquoted),
        _ => None,
    }
}

/// An unquoted value takes `/`, so only `>` ends the tag after it.
fn in_unquoted_value(byte: u8) -> Option<TagState> {
    match byte {
        _ if is_unquoted_char(byte) => Some(TagState::Unquoted),
        _ if is_blank(byte) => Some(TagState::Between { spaced: true }),
        b'>' => Some(TagState::Done),
        _ => None,
    }
}

impl FenceLineScanner {
    pub(super) fn push_angle(&mut self, byte: u8) {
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

    pub(super) fn push_bang(&mut self, byte: u8) {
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

    pub(super) fn push_bang_dash(&mut self, byte: u8) {
        if byte == b'-' {
            self.html(2);
        } else {
            self.text(false);
        }
    }

    pub(super) fn push_cdata(&mut self, byte: u8) {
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

    pub(super) fn push_close_slash(&mut self, byte: u8) {
        if byte.is_ascii_alphabetic() {
            self.start_tag(byte);
        } else {
            self.text(false);
        }
    }

    pub(super) fn start_tag(&mut self, byte: u8) {
        self.tag[0] = byte.to_ascii_lowercase();
        self.tag_len = 1;
        self.phase = Phase::TagName;
    }

    pub(super) fn push_tag_name(&mut self, byte: u8) {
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
    pub(super) fn after_tag_name(&mut self, next: Option<u8>) {
        let name = self.tag_name();
        let delimited = matches!(next, None | Some(b' ' | b'\t' | b'>'));
        if !self.closing && is_raw_tag(name) {
            // A raw tag starts a block only as itself (`<pre>`, not `<pre/>`).
            if delimited {
                self.html(1);
            } else {
                self.text(false);
            }
            return;
        }
        if is_block_tag(name) && (delimited || next == Some(b'/')) {
            self.block_tag(next);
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

    /// A block tag's name ended at `next`: a block starts, unless a `/`
    /// follows that does not end the tag.
    fn block_tag(&mut self, next: Option<u8>) {
        if next == Some(b'/') {
            self.phase = Phase::Tag(TagState::Slash);
            self.block_tag_slash = true;
        } else {
            self.html(6);
        }
    }

    pub(super) fn tag_name(&self) -> &[u8] {
        let len = usize::from(self.tag_len);
        if len > self.tag.len() {
            // Longer than any name of interest.
            &[]
        } else {
            &self.tag[..len]
        }
    }

    pub(super) fn push_tag(&mut self, state: TagState, byte: u8) {
        if state == TagState::Slash && byte == b'>' && self.block_tag_slash {
            self.html(6);
            return;
        }
        match state.next(byte) {
            Some(next) => self.phase = Phase::Tag(next),
            None => self.text(false),
        }
    }

    /// The line ended in a complete tag's `state`.
    pub(super) fn end_tag(&mut self, state: TagState) {
        if state == TagState::Done {
            self.html(7);
        } else {
            self.class.set_tail(Tail::Text, sat(self.token));
        }
    }

    /// The token starts an HTML block of `kind`.
    pub(super) fn html(&mut self, kind: u8) {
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
}

/// The kinds (bits 1 to 5) whose end marker ends `recent` (the last bytes,
/// lowercased, ending in `>`), given that `available` bytes were read.
pub(super) fn ends_here(recent: &[u8; 11], available: u32) -> u8 {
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
pub(super) fn is_raw_tag(name: &[u8]) -> bool {
    matches!(name, b"pre" | b"script" | b"style" | b"textarea")
}

/// CommonMark's kind 6 tags (0.31), whose blocks end at a blank line.
pub(super) fn is_block_tag(name: &[u8]) -> bool {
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

pub(super) fn is_attr_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || matches!(byte, b'_' | b':')
}

pub(super) fn is_attr_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-')
}

pub(super) fn is_unquoted_char(byte: u8) -> bool {
    !matches!(
        byte,
        b' ' | b'\t' | b'"' | b'\'' | b'=' | b'<' | b'>' | b'`'
    )
}
