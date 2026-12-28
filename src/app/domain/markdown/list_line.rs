//! The markers a line starts with, as far as typing needs them: what the next
//! line starts with after Enter, and how far a list item is indented.
//!
//! Looks at the start of one line only. Whether the line is code is for the
//! caller to say.

use std::ops::Range;

/// Columns from one tab stop to the next, as Markdown counts them.
const TAB_STOP: usize = 4;
/// Markdown takes no longer number for that of a list item.
const MAX_NUMBER_DIGITS: usize = 9;

/// What Enter does at the end of a line's `head`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Continuation {
    /// Starts a line with these markers and this indentation.
    Starts(String),
    /// Leaves the list or quote: the markers from this char of the line on
    /// are taken away, and no line is added.
    Leaves { from: usize },
}

/// Whether `line` may be a code fence, in a list or quote or not. True for
/// some lines that are none.
pub(crate) fn may_open_fence(line: &str) -> bool {
    let markers = |ch: char| " \t>-+*.)".contains(ch) || ch.is_ascii_digit();
    line.trim_start_matches(markers).starts_with(['`', '~'])
}

/// The spaces and tabs `line` starts with.
pub(crate) fn indentation(line: &str) -> &str {
    let text = line.trim_start_matches([' ', '\t']);
    &line[..line.len() - text.len()]
}

/// Columns `indentation` takes.
pub(crate) fn columns(indentation: &str) -> usize {
    indentation.chars().fold(0, |column, ch| match ch {
        '\t' => column + TAB_STOP - column % TAB_STOP,
        _ => column + 1,
    })
}

/// Spaces (tabs as well if `tabs`) that take `columns`.
pub(crate) fn indentation_of(columns: usize, tabs: bool) -> String {
    let tabs = if tabs { columns / TAB_STOP } else { 0 };
    "\t".repeat(tabs) + &" ".repeat(columns - tabs * TAB_STOP)
}

/// What Enter does after `head`, the text of a line before the caret.
/// `ends`: nothing but spaces follows the caret on its line. `in_text`: the
/// line is known to be in no list, so that a number at its start is text.
pub(crate) fn continuation(head: &str, ends: bool, in_text: bool) -> Continuation {
    let quote = quote_end(head);
    let item = Item::at(head, quote).filter(|item| !(in_text && item.is_later_number(head)));
    let Some(item) = item else {
        return if quote > 0 && ends && head[quote..].trim().is_empty() {
            Continuation::Leaves { from: 0 }
        } else if quote > 0 {
            Continuation::Starts(head[..quote].to_owned())
        } else {
            Continuation::Starts(indentation(head).to_owned())
        };
    };
    if ends && head[item.content..].trim().is_empty() {
        return Continuation::Leaves { from: quote };
    }
    let before = &head[..item.marker.start];
    let gap = &head[item.marker.end..item.box_start.unwrap_or(item.content)];
    let marker = next_marker(&head[item.marker.clone()]);
    let task = item.box_start.map_or("", |_| "[ ] ");
    Continuation::Starts(format!("{before}{marker}{gap}{task}"))
}

/// The columns a list item's text is indented by past its marker's start,
/// if `line` starts with one (in no quote).
pub(crate) fn item_width(line: &str) -> Option<usize> {
    let item = Item::at(line, 0)?;
    let gap = item.box_start.unwrap_or(item.content) - item.marker.end;
    // More space than this belongs to the text.
    let gap = if gap > TAB_STOP { 1 } else { gap };
    Some(item.marker.len() + gap)
}

/// Where the text of `line` starts, past its indentation and the markers of a
/// quote, a list item and a heading.
pub(crate) fn content_start(line: &str) -> usize {
    let quote = quote_end(line);
    let start = Item::at(line, quote).map_or(quote, |item| item.content);
    let start = start + indentation(&line[start..]).len();
    let text = line[start..].trim_start_matches('#');
    let hashes = line.len() - start - text.len();
    if (1..=6).contains(&hashes) && text.starts_with([' ', '\t']) {
        start + hashes + indentation(text).len()
    } else {
        start
    }
}

/// The end of the `>` markers `head` starts with, and of the space after the
/// last one; 0 without any.
fn quote_end(head: &str) -> usize {
    let mut end = 0;
    loop {
        let next = end + indentation(&head[end..]).len();
        if !head[next..].starts_with('>') {
            return end;
        }
        end = next + 1 + usize::from(head[next + 1..].starts_with([' ', '\t']));
    }
}

/// A list item's marker, as bytes of its line (all before the content is
/// ASCII, so they are chars as well).
struct Item {
    marker: Range<usize>,
    /// Where the check box of a task starts.
    box_start: Option<usize>,
    content: usize,
}

impl Item {
    fn at(line: &str, from: usize) -> Option<Self> {
        let start = from + indentation(&line[from..]).len();
        let text = &line[start..];
        if is_rule(text) {
            return None;
        }
        let marker = start..start + marker_len(text)?;
        let gap = indentation(&line[marker.end..]).len();
        if gap == 0 {
            return None;
        }
        let text = marker.end + gap;
        let task = task_box_len(&line[text..]);
        Some(Self {
            marker,
            box_start: task.map(|_| text),
            content: text + task.unwrap_or(0),
        })
    }

    /// Whether this is a number that cannot start a list in the middle of
    /// text.
    fn is_later_number(&self, line: &str) -> bool {
        let marker = &line[self.marker.clone()];
        marker.len() > 1 && marker[..marker.len() - 1].parse() != Ok(1_u32)
    }
}

/// Bytes of the bullet, or the number with its `.` or `)`.
fn marker_len(text: &str) -> Option<usize> {
    if text.starts_with(['-', '+', '*']) {
        return Some(1);
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let closed = text[digits..].starts_with(['.', ')']);
    (closed && (1..=MAX_NUMBER_DIGITS).contains(&digits)).then_some(digits + 1)
}

/// Bytes of a check box and the space after it.
fn task_box_len(text: &str) -> Option<usize> {
    let after = ["[ ]", "[x]", "[X]"]
        .iter()
        .find_map(|task| text.strip_prefix(task))?;
    let gap = indentation(after).len();
    (gap > 0 || after.is_empty()).then_some(3 + gap)
}

/// A line such as `* * *`, which divides the text.
fn is_rule(text: &str) -> bool {
    let mark = text.as_bytes().first().copied().unwrap_or_default();
    let marks = || text.bytes().filter(|byte| !matches!(byte, b' ' | b'\t'));
    matches!(mark, b'-' | b'*') && marks().count() >= 3 && marks().all(|byte| byte == mark)
}

/// The marker of the item after the one with `marker`: the same bullet, or
/// the next number, with as many leading zeros.
fn next_marker(marker: &str) -> String {
    let (number, close) = marker.split_at(marker.len() - 1);
    let next = number.parse::<u32>().map(|number| number + 1);
    match next {
        Ok(next) if next.to_string().len() <= MAX_NUMBER_DIGITS => {
            format!("{next:0width$}{close}", width = number.len())
        }
        _ => marker.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Continuation, columns, content_start, continuation, indentation_of, item_width};

    #[test]
    fn a_line_continues_what_the_one_before_it_is() {
        for (head, next) in [
            ("plain", ""),
            ("", ""),
            (" \t deep", " \t "),
            ("- a", "- "),
            ("  * a", "  * "),
            ("+\ta", "+\t"),
            ("-   wide", "-   "),
            ("1. a", "2. "),
            ("9) a", "10) "),
            ("007. a", "008. "),
            ("999999999. a", "999999999. "),
            ("- [x] done", "- [ ] "),
            ("3. [ ] open", "4. [ ] "),
            ("> quote", "> "),
            (">quote", ">"),
            ("> > two", "> > "),
            ("> - a", "> - "),
            (">   1. a", ">   2. "),
            ("- [link](x)", "- "),
            // No markers.
            ("-a", ""),
            ("1.a", ""),
            ("-", ""),
            ("1234567890. a", ""),
            ("* * *", ""),
            ("  - - -", "  "),
            ("**bold** text", ""),
            ("é - a", ""),
        ] {
            let expected = Continuation::Starts(next.to_owned());
            assert_eq!(continuation(head, true, false), expected, "{head:?}");
            assert_eq!(continuation(head, false, false), expected, "{head:?}");
        }
    }

    #[test]
    fn an_empty_item_or_quote_is_left_unless_text_follows_the_caret() {
        for (head, from, next) in [
            ("- ", 0, "- "),
            ("    2. ", 0, "    3. "),
            ("- [ ] ", 0, "- [ ] "),
            ("- [ ]", 0, "- [ ] "),
            ("> ", 0, "> "),
            ("> > ", 0, "> > "),
            ("> - ", 2, "> - "),
        ] {
            let left = Continuation::Leaves { from };
            assert_eq!(continuation(head, true, false), left, "{head:?}");
            let split = Continuation::Starts(next.to_owned());
            assert_eq!(continuation(head, false, false), split, "{head:?}");
        }
    }

    #[test]
    fn a_number_inside_a_paragraph_is_text() {
        let next = |head| continuation(head, false, true);
        assert_eq!(next("1986. A year"), Continuation::Starts(String::new()));
        assert_eq!(next("1. One"), Continuation::Starts("2. ".to_owned()));
        assert_eq!(next("- a"), Continuation::Starts("- ".to_owned()));
    }

    #[test]
    fn the_text_of_a_line_starts_past_its_markers() {
        for (line, text) in [
            ("text", "text"),
            ("  text", "text"),
            ("- [x] done", "done"),
            ("> 1. # head", "head"),
            ("### head", "head"),
            ("#tag", "#tag"),
            ("* * *", "* * *"),
        ] {
            assert_eq!(&line[content_start(line)..], text);
        }
    }

    #[test]
    fn widths_count_tabs_to_their_stop() {
        assert_eq!(columns("\t"), 4);
        assert_eq!(columns("  \t "), 5);
        assert_eq!(indentation_of(6, true), "\t  ");
        assert_eq!(indentation_of(6, false), "      ");
        for (line, width) in [
            ("- a", Some(2)),
            ("10. a", Some(4)),
            ("- [ ] a", Some(2)),
            ("-       code", Some(2)),
            ("text", None),
            ("> - a", None),
        ] {
            assert_eq!(item_width(line), width, "{line:?}");
        }
    }
}
