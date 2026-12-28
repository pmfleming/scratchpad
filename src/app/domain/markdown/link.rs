//! Web addresses and links, on one line. Pure over `&str`.

use super::inline::InlineSpans;
use std::borrow::Cow;
use std::ops::Range;

/// A longer address is taken for text.
const MAX_ADDRESS_BYTES: usize = 8 * 1024;
const SCHEMES: [&str; 3] = ["https://", "http://", "mailto:"];

/// A link in a text, in bytes of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) whole: Range<usize>,
    /// Its text, or its address where it has no text.
    pub(crate) shown: Range<usize>,
    pub(crate) address: Range<usize>,
}

/// The links of `text`, a line or a table cell. One that others are in comes
/// after them.
pub(crate) fn links_in(text: &str) -> Vec<Link> {
    let mut found = InlineSpans::default();
    found.scan(text, 0);
    found.links
}

/// The link with a text of its own that all of `range` is in.
pub(crate) fn link_around(text: &str, range: &Range<usize>) -> Option<Link> {
    let mut links = links_in(text);
    links.retain(|link| {
        link.shown != link.address
            && link.whole.start < range.end
            && range.start < link.whole.end
            && link.whole.start <= range.start
            && range.end <= link.whole.end
    });
    links.pop()
}

/// Whether a part of `range` is in a link of `text`.
pub(crate) fn touches_link(text: &str, range: &Range<usize>) -> bool {
    let links = links_in(text);
    let touches = |link: &Link| link.whole.start < range.end && range.start < link.whole.end;
    links.iter().any(touches)
}

/// Where the link that holds byte `at` of `text` leads, as written.
pub(crate) fn address_at(text: &str, at: usize) -> Option<Cow<'_, str>> {
    let links = links_in(text);
    let link = links.iter().rev().find(|link| link.whole.contains(&at))?;
    let address = &text[link.address.clone()];
    (!address.is_empty()).then(|| without_escapes(address))
}

/// `text` without the backslashes that make punctuation literal.
fn without_escapes(text: &str) -> Cow<'_, str> {
    if !text.contains('\\') {
        return Cow::Borrowed(text);
    }
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let escapes = ch == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation);
        plain.push(if escapes {
            chars.next().unwrap_or(ch)
        } else {
            ch
        });
    }
    Cow::Owned(plain)
}

/// Whether `text` has what every link has: `](`, or the end of a scheme.
pub(super) fn may_hold_links(text: &str) -> bool {
    let bytes = text.as_bytes();
    memchr::memchr2_iter(b']', b':', bytes).any(|at| match bytes[at] {
        b']' => bytes.get(at + 1) == Some(&b'('),
        _ => bytes[at + 1..].starts_with(b"//") || ends_with_mailto(&bytes[..at]),
    })
}

fn ends_with_mailto(bytes: &[u8]) -> bool {
    let word = bytes.len().checked_sub(6).map(|start| &bytes[start..]);
    word.is_some_and(|word| word.eq_ignore_ascii_case(b"mailto"))
}

/// The scheme that `text` starts with.
fn scheme_of(text: &str) -> Option<&'static str> {
    SCHEMES.into_iter().find(|scheme| {
        text.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    })
}

/// The end of the address, with nothing around it, that starts at `at`.
/// Punctuation that ends a sentence or closes a bracket is not part of it.
/// `Err`: there is none, and how many bytes were read to find that.
pub(super) fn bare_address(text: &str, at: usize) -> Result<usize, usize> {
    let scheme = scheme_of(&text[at..]).ok_or(0_usize)?;
    if at > 0 && text.as_bytes()[at - 1].is_ascii_alphanumeric() {
        return Err(0);
    }
    let rest = &text[at + scheme.len()..];
    let read = bare_end(rest);
    let rest = &rest[..read];
    let trailing = |ch: char| "?!.,:;*_~'\"".contains(ch);
    let rest = rest.trim_end_matches(trailing);
    let leads_somewhere = if scheme == "mailto:" {
        rest.contains('@')
    } else {
        rest.starts_with(|ch: char| ch.is_alphanumeric() || ch == '[')
    };
    leads_somewhere
        .then(|| at + scheme.len() + rest.len())
        .ok_or(read)
}

/// Where `text` has something that no address goes on after.
fn bare_end(text: &str) -> usize {
    let (mut round, mut square) = (0_usize, 0_usize);
    let mut closes = |ch: char| {
        let (depth, opens) = match ch {
            '(' | ')' => (&mut round, ch == '('),
            '[' | ']' => (&mut square, ch == '['),
            _ => return false,
        };
        if opens {
            *depth += 1;
        } else if *depth == 0 {
            return true;
        } else {
            *depth -= 1;
        }
        false
    };
    let ends = |ch: char| {
        ch.is_whitespace()
            || ch.is_control()
            || matches!(ch, '<' | '>' | '"' | '`')
            // Punctuation of Chinese and Japanese, which has no space after it.
            || matches!(ch, '\u{3001}'..='\u{303f}' | '\u{ff01}'..='\u{ff0f}' | '\u{ff1a}'..='\u{ff20}')
    };
    text.find(|ch| ends(ch) || closes(ch)).unwrap_or(text.len())
}

/// The address from `at` to the `>` after it.
pub(super) fn in_angles(text: &str, at: usize) -> Option<Range<usize>> {
    let length = text[at..].find(|ch: char| ch.is_whitespace() || matches!(ch, '<' | '>'))?;
    let end = at + length;
    (text.as_bytes()[end] == b'>' && address(&text[at..end]).is_some()).then_some(at..end)
}

/// The address of a link from after its `(`, and the end of the link; or how
/// many bytes were read to find that there is none.
pub(super) fn destination(text: &str, from: usize) -> Result<(Range<usize>, usize), usize> {
    let bytes = text.as_bytes();
    let start = after_blanks(bytes, from);
    let (address, after) = if bytes.get(start) == Some(&b'<') {
        let end = unescaped(bytes, start + 1, b'>').ok_or(bytes.len() - from)?;
        (start + 1..end, end + 1)
    } else {
        let end = address_end(bytes, start);
        (start..end, end)
    };
    let mut at = after_blanks(bytes, after);
    if at > after
        && let Some(quote @ (b'"' | b'\'' | b'(')) = bytes.get(at)
    {
        let close = if *quote == b'(' { b')' } else { *quote };
        let end = unescaped(bytes, at + 1, close).ok_or(bytes.len() - from)?;
        at = after_blanks(bytes, end + 1);
    }
    if bytes.get(at) == Some(&b')') {
        Ok((address, at + 1))
    } else {
        Err(at - from + 1)
    }
}

fn after_blanks(bytes: &[u8], from: usize) -> usize {
    let blanks = bytes[from..].iter();
    from + blanks
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count()
}

/// The first `wanted` from `from` on that no backslash is before.
fn unescaped(bytes: &[u8], from: usize, wanted: u8) -> Option<usize> {
    let mut at = from;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 1,
            byte if byte == wanted => return Some(at),
            _ => {}
        }
        at += 1;
    }
    None
}

/// Where an address without angle brackets ends: at a blank, or at the `)`
/// that has no `(` in it.
fn address_end(bytes: &[u8], from: usize) -> usize {
    let mut depth = 0_usize;
    let mut at = from;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' if bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation) => at += 1,
            b'(' => depth += 1,
            b')' if depth == 0 => break,
            b')' => depth -= 1,
            byte if byte <= b' ' => break,
            _ => {}
        }
        at += 1;
    }
    at.min(bytes.len())
}

/// `text` as an address that can be opened: one word, with a scheme that
/// leads to a page or to mail. Spaces around it are left out.
pub(crate) fn address(text: &str) -> Option<&str> {
    let text = text.trim();
    let scheme = scheme_of(text)?;
    let whole = |ch: char| ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>');
    let fits = (scheme.len() + 1..=MAX_ADDRESS_BYTES).contains(&text.len());
    (fits && !text.contains(whole)).then_some(text)
}

/// The Markdown for a link to `address`, in a table cell too.
pub(crate) fn link_to(label: &str, address: &str) -> String {
    let label = escaped_label(label);
    let address = address.replace('|', "%7C");
    if is_balanced(&address, '(', ')') {
        return format!("[{label}]({address})");
    }
    let address = address.replace('(', "%28").replace(')', "%29");
    format!("[{label}]({address})")
}

/// `label` as the text of a link: brackets that do not pair up would end it.
pub(crate) fn escaped_label(label: &str) -> String {
    if is_balanced(label, '[', ']') {
        return label.to_owned();
    }
    let mut escaped = String::with_capacity(label.len() + 4);
    let mut after_backslash = false;
    for ch in label.chars() {
        if matches!(ch, '[' | ']') && !after_backslash {
            escaped.push('\\');
        }
        escaped.push(ch);
        after_backslash = ch == '\\' && !after_backslash;
    }
    escaped
}

/// Whether every `open` has a `close` after it, those after a backslash not
/// counted.
fn is_balanced(text: &str, open: char, close: char) -> bool {
    let (mut depth, mut after_backslash) = (0_usize, false);
    for ch in text.chars() {
        if ch == open && !after_backslash {
            depth += 1;
        } else if ch == close && !after_backslash {
            let Some(less) = depth.checked_sub(1) else {
                return false;
            };
            depth = less;
        }
        after_backslash = ch == '\\' && !after_backslash;
    }
    depth == 0 && !after_backslash
}

#[cfg(test)]
mod tests {
    use super::{address, link_to};

    #[test]
    fn an_address_is_one_word_with_a_known_scheme() {
        for text in ["https://a.b", " HTTP://a.b/c?d=e#f\n", "mailto:me@a.b"] {
            assert_eq!(address(text), Some(text.trim()), "{text:?}");
        }
        for text in [
            "",
            "https://",
            "a.b",
            "https://a b",
            "https://a\nhttps://b",
            "file:///a",
            "é",
            "javascript:x",
            "see https://a.b",
        ] {
            assert_eq!(address(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_link_ends_where_it_should() {
        for (label, to, link) in [
            ("a", "https://b", "[a](https://b)"),
            ("a [b] c", "https://b/(c)", "[a [b] c](https://b/(c))"),
            ("a] b", "https://b", "[a\\] b](https://b)"),
            ("a \\] b", "https://b", "[a \\] b](https://b)"),
            ("a", "https://b/c)", "[a](https://b/c%29)"),
            ("a", "https://b/c|d", "[a](https://b/c%7Cd)"),
            ("a\\", "https://b", "[a\\](https://b)"),
        ] {
            assert_eq!(link_to(label, to), link);
        }
    }
}
