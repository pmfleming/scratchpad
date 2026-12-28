//! Web addresses and links, on one line. Pure over `&str`.

/// A longer address is taken for text.
const MAX_ADDRESS_BYTES: usize = 8 * 1024;
const SCHEMES: [&str; 3] = ["https://", "http://", "mailto:"];

/// `text` as an address that can be opened: one word, with a scheme that
/// leads to a page or to mail. Spaces around it are left out.
pub(crate) fn address(text: &str) -> Option<&str> {
    let text = text.trim();
    let scheme = SCHEMES.iter().find(|scheme| {
        text.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    })?;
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
