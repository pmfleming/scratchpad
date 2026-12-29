//! Switching bold and italic on and off in one line, or in one cell of a
//! table. Pure over `&str`; places are bytes of the text given.

use super::inline::{InlineKind, InlineSpans};
use super::link::{Link, links_in};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Emphasis {
    Strong,
    Italic,
}

impl Emphasis {
    pub(crate) fn marker(self) -> &'static str {
        match self {
            Self::Strong => "**",
            Self::Italic => "*",
        }
    }

    /// Whether a run of `length` marker characters has this one in it.
    fn is_in_run(self, length: usize) -> bool {
        length == self.marker().len() || length == 3
    }
}

/// Text that takes the place of a range, in order and apart.
pub(crate) type MarkerEdit = (Range<usize>, &'static str);

/// What the key does at a caret.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AtCaret {
    /// The caret goes past the closing marker it is at, or back before it.
    Goes(usize),
    Edits(Vec<MarkerEdit>),
    /// A pair of markers goes in around the caret.
    Opens,
}

/// What the key does to a selection.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum InSelection {
    /// It has the emphasis; the edits take it away.
    On(Vec<MarkerEdit>),
    /// The edits give it the emphasis as a whole.
    Off(Vec<MarkerEdit>),
}

pub(crate) fn emphasis_at_caret(text: &str, caret: usize, emphasis: Emphasis) -> AtCaret {
    let spans = spans(text);
    let marker = emphasis.marker();
    if let Some(content) = enclosing(&spans, &(caret..caret), emphasis) {
        let close = content.end + marker.len();
        return match caret {
            _ if caret == close => AtCaret::Goes(content.end),
            _ if caret >= content.end => AtCaret::Goes(close),
            _ => AtCaret::Edits(without(&content, emphasis).into()),
        };
    }
    let (before, after) = text.split_at(caret);
    let run = |text: &mut dyn Iterator<Item = char>| text.take_while(|&ch| ch == '*').count();
    let (left, right) = (run(&mut before.chars().rev()), run(&mut after.chars()));
    if left == right && emphasis.is_in_run(left) {
        let length = marker.len();
        return AtCaret::Edits(vec![(caret - length..caret + length, "")]);
    }
    if let Some(code) = code_around(&spans, &(caret..caret)) {
        return AtCaret::Edits(with(&code, emphasis).into());
    }
    let whole = with_whole_links(text, caret..caret);
    if !whole.is_empty() {
        return AtCaret::Edits(with(&whole, emphasis).into());
    }
    match word_around(text, caret) {
        Some(word) => AtCaret::Edits(with(&word, emphasis).into()),
        None => AtCaret::Opens,
    }
}

/// `None` when nothing but spaces is selected.
pub(crate) fn emphasis_in(
    text: &str,
    selection: Range<usize>,
    emphasis: Emphasis,
) -> Option<InSelection> {
    let mut selected = trimmed(text, selection)?;
    let spans = spans(text);
    if let Some(content) = enclosing(&spans, &selected, emphasis) {
        return Some(InSelection::On(without(&content, emphasis).into()));
    }
    selected = with_whole_spans(text, &spans, selected, emphasis);
    let within = |span: &Range<usize>| selected.start <= span.start && span.end <= selected.end;
    let same = spans.iter().filter(|(_, kind)| is_kind(*kind, emphasis));
    let same = same.map(|(span, _)| span).filter(|span| within(span));
    let mut inner: Vec<_> = same.flat_map(|span| without(span, emphasis)).collect();
    let [open, close] = with(&selected, emphasis);
    inner.push(open);
    inner.push(close);
    // An opening marker before one that goes, a closing one after it.
    inner.sort_by_key(|(range, _)| (range.start, range.end));
    Some(InSelection::Off(merged(text, inner)))
}

/// `[from, to)` of the word `at` is inside of, not at an end of.
pub(crate) fn word_around(text: &str, at: usize) -> Option<Range<usize>> {
    let in_word =
        |ch: &char| ch.is_alphanumeric() || matches!(ch, '\'' | '’' | '\u{300}'..='\u{36f}');
    let length = |chars: &mut dyn Iterator<Item = char>| -> usize {
        chars.take_while(in_word).map(char::len_utf8).sum()
    };
    let (before, after) = text.split_at(at);
    let (left, right) = (
        length(&mut before.chars().rev()),
        length(&mut after.chars()),
    );
    (left > 0 && right > 0).then(|| at - left..at + right)
}

/// `range` without the spaces at its ends; `None` if it has nothing else.
pub(crate) fn trimmed(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let selected = &text[range.clone()];
    let start = range.start + (selected.len() - selected.trim_start().len());
    let selected = selected.trim();
    (!selected.is_empty()).then(|| start..start + selected.len())
}

/// Whether a part of `range` is in a code span of `text`.
pub(crate) fn touches_code(text: &str, range: &Range<usize>) -> bool {
    spans(text).iter().any(|(span, kind)| {
        *kind == InlineKind::Code && span.start < range.end && range.start < span.end
    })
}

/// Whether `range` is in a code span of `text`, and not all of it.
pub(crate) fn is_in_code(text: &str, range: &Range<usize>) -> bool {
    code_around(&spans(text), range).is_some()
}

/// The code span, its backticks counted, that has `range` inside of it.
fn code_around(spans: &[(Range<usize>, InlineKind)], range: &Range<usize>) -> Option<Range<usize>> {
    let holds = |span: &Range<usize>| span.start < range.end && range.start < span.end;
    let within = |span: &Range<usize>| span.start <= range.start && range.end <= span.end;
    let code = spans.iter().filter(|(_, kind)| *kind == InlineKind::Code);
    let mut code = code.map(|(span, _)| span);
    code.find(|span| holds(span) && within(span) && *span != range)
        .cloned()
}

/// `range` and all of each link it is in more than the text of: a marker in
/// an address would change where it leads.
fn with_whole_links(text: &str, mut range: Range<usize>) -> Range<usize> {
    for Link {
        whole,
        shown,
        address,
    } in links_in(text)
    {
        let in_text = shown != address && shown.start <= range.start && range.end <= shown.end;
        if !in_text && whole.start < range.end && range.start < whole.end {
            range = range.start.min(whole.start)..range.end.max(whole.end);
        }
    }
    range
}

/// `selected` and all of each span and link that is partly in it: markers
/// around only a part would cross those of the span.
fn with_whole_spans(
    text: &str,
    spans: &[(Range<usize>, InlineKind)],
    mut selected: Range<usize>,
    emphasis: Emphasis,
) -> Range<usize> {
    loop {
        let before = selected.clone();
        selected = with_whole_links(text, selected);
        for (span, kind) in spans {
            selected = with_whole_span(selected, span, *kind, emphasis);
        }
        // One that was taken in whole can reach into another.
        if selected == before {
            return selected;
        }
    }
}

/// `selected` and all of `span` if that is partly in it. Inside of another
/// emphasis there is room for the markers of `emphasis`.
fn with_whole_span(
    selected: Range<usize>,
    span: &Range<usize>,
    kind: InlineKind,
    emphasis: Emphasis,
) -> Range<usize> {
    let outer = whole_span(span, kind);
    let inside = span.start <= selected.start && selected.end <= span.end;
    let has_room = inside && kind != InlineKind::Code && !is_kind(kind, emphasis);
    if has_room || outer.end <= selected.start || selected.end <= outer.start {
        return selected;
    }
    selected.start.min(outer.start)..selected.end.max(outer.end)
}

/// `span` with its markers.
fn whole_span(span: &Range<usize>, kind: InlineKind) -> Range<usize> {
    let length = match kind {
        InlineKind::Strong => Emphasis::Strong.marker().len(),
        InlineKind::Italic => Emphasis::Italic.marker().len(),
        _ => 0,
    };
    span.start - length..span.end + length
}

/// The code spans and the text of the emphasised ones.
fn spans(text: &str) -> Vec<(Range<usize>, InlineKind)> {
    let mut spans = InlineSpans::default();
    spans.scan(text, 0);
    let spans = spans.spans.into_iter();
    spans
        .filter(|span| span.kind != InlineKind::Marker)
        .map(|span| (span.bytes, span.kind))
        .collect()
}

fn is_kind(kind: InlineKind, emphasis: Emphasis) -> bool {
    match emphasis {
        Emphasis::Strong => kind == InlineKind::Strong,
        Emphasis::Italic => kind == InlineKind::Italic,
    }
}

/// The text of the smallest span with `emphasis` that `selected` is in, its
/// markers counted.
fn enclosing(
    spans: &[(Range<usize>, InlineKind)],
    selected: &Range<usize>,
    emphasis: Emphasis,
) -> Option<Range<usize>> {
    let length = emphasis.marker().len();
    let holds = |span: &Range<usize>| {
        span.start - length <= selected.start && selected.end <= span.end + length
    };
    let spans = spans.iter().filter(|(_, kind)| is_kind(*kind, emphasis));
    let spans = spans.map(|(span, _)| span).filter(|span| holds(span));
    spans.min_by_key(|span| span.len()).cloned()
}

/// The edits that take the markers around `content` away.
fn without(content: &Range<usize>, emphasis: Emphasis) -> [MarkerEdit; 2] {
    let length = emphasis.marker().len();
    [
        (content.start - length..content.start, ""),
        (content.end..content.end + length, ""),
    ]
}

/// The edits that put markers around `content`.
fn with(content: &Range<usize>, emphasis: Emphasis) -> [MarkerEdit; 2] {
    let marker = emphasis.marker();
    [
        (content.start..content.start, marker),
        (content.end..content.end, marker),
    ]
}

/// `edits` of `text` without a marker put where the same one goes.
fn merged(text: &str, edits: Vec<MarkerEdit>) -> Vec<MarkerEdit> {
    // Whether `put` puts the marker that `gone` takes away.
    let same = |put: &MarkerEdit, gone: &MarkerEdit| {
        put.0.is_empty() && gone.1.is_empty() && text[gone.0.clone()] == *put.1
    };
    let mut merged: Vec<MarkerEdit> = Vec::with_capacity(edits.len());
    for edit in edits {
        let undoes = merged.last().is_some_and(|last| {
            last.0.end == edit.0.start && (same(last, &edit) || same(&edit, last))
        });
        if undoes {
            merged.pop();
        } else {
            merged.push(edit);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::{AtCaret, Emphasis, InSelection, MarkerEdit, emphasis_at_caret, emphasis_in};
    use Emphasis::{Italic, Strong};

    fn applied(text: &str, edits: &[MarkerEdit]) -> String {
        let mut text = text.to_owned();
        for (range, marker) in edits.iter().rev() {
            text.replace_range(range.clone(), marker);
        }
        text
    }

    /// `text` with its selection between `[` and `]`.
    fn selected(text: &str) -> (String, std::ops::Range<usize>) {
        let start = text.find('[').unwrap();
        let end = text.find(']').unwrap() - 1;
        (text.replace(['[', ']'], ""), start..end)
    }

    #[test]
    fn a_selection_is_given_the_emphasis_as_a_whole_or_loses_it() {
        for (text, emphasis, on, after) in [
            ("a [word] b", Strong, false, "a **word** b"),
            ("a [word] b", Italic, false, "a *word* b"),
            ("a[ word ]b", Strong, false, "a **word** b"),
            ("a **[word]** b", Strong, true, "a word b"),
            ("a [**word**] b", Strong, true, "a word b"),
            ("a __[word]__ b", Strong, true, "a word b"),
            ("__a[__ b]", Strong, false, "**a b**"),
            ("[a __b]__", Strong, false, "**a b**"),
            ("_a[_ b]", Italic, false, "*a b*"),
            ("**one [two] three**", Strong, true, "one two three"),
            ("**[word]**", Italic, false, "***word***"),
            ("***[word]***", Italic, true, "**word**"),
            ("***[word]***", Strong, true, "*word*"),
            ("[**a** and **b**]", Strong, false, "**a and b**"),
            ("**a [b** c]", Strong, false, "**a b c**"),
            ("[a **b] c**", Strong, false, "**a b c**"),
            ("[a *b* c]", Strong, false, "**a *b* c**"),
            ("x `co[d]e` y", Strong, false, "x **`code`** y"),
            ("[é漢]", Strong, false, "**é漢**"),
            // Partly in the other emphasis, which is taken in whole.
            ("**a [b** c]", Italic, false, "***a b** c*"),
            ("[a **b] c**", Italic, false, "*a **b c***"),
            ("__a [b__ c]", Italic, false, "*__a b__ c*"),
            ("*a [b* c]", Strong, false, "***a b* c**"),
            ("**a [b] c**", Italic, false, "**a *b* c**"),
            ("**[a** b *c] d*", Italic, false, "***a** b c d*"),
        ] {
            let (plain, range) = selected(text);
            let (was_on, edits) = match emphasis_in(&plain, range, emphasis).unwrap() {
                InSelection::On(edits) => (true, edits),
                InSelection::Off(edits) => (false, edits),
            };
            assert_eq!(was_on, on, "{text:?}");
            assert_eq!(applied(&plain, &edits), after, "{text:?}");
        }
        assert_eq!(emphasis_in("a   b", 1..4, Strong), None);
    }

    /// The letters of `text` that have the emphasis.
    fn letters_in(text: &str, emphasis: Emphasis) -> String {
        let spans = super::spans(text);
        let is_in = |at: usize| {
            let mut spans = spans.iter();
            spans.any(|(span, kind)| super::is_kind(*kind, emphasis) && span.contains(&at))
        };
        let letters = text.char_indices().filter(|(_, ch)| ch.is_alphabetic());
        letters
            .filter(|(at, _)| is_in(*at))
            .map(|(_, ch)| ch)
            .collect()
    }

    #[test]
    fn whatever_is_selected_gets_the_emphasis_and_the_other_one_stays() {
        let text = "a **b c** d *e f* g **h *i j* k** l ***m n*** o `p q` r";
        for (emphasis, other) in [(Italic, Strong), (Strong, Italic)] {
            for start in 0..text.len() {
                for end in start + 1..=text.len() {
                    let Some(InSelection::Off(edits)) = emphasis_in(text, start..end, emphasis)
                    else {
                        continue;
                    };
                    let after = applied(text, &edits);
                    let context = format!("{:?} {emphasis:?}: {after}", &text[start..end]);
                    let now = letters_in(&after, emphasis);
                    let selected = text[start..end].chars().filter(|ch| ch.is_alphabetic());
                    assert!(selected.clone().all(|ch| now.contains(ch)), "{context}");
                    let (kept, was) = (letters_in(&after, other), letters_in(text, other));
                    assert_eq!(kept, was, "{context}");
                }
            }
        }
    }

    #[test]
    fn at_a_caret_the_word_around_it_or_the_pair_it_is_in_counts() {
        for (text, emphasis, after) in [
            ("a wo|rd b", Strong, "a **word** b"),
            ("don|'t", Italic, "*don't*"),
            ("a **wo|rd** b", Strong, "a word b"),
            ("a **|word** b", Strong, "a word b"),
            ("a **|** b", Strong, "a  b"),
            ("a *|* b", Italic, "a  b"),
            ("a ***|*** b", Italic, "a **** b"),
        ] {
            let caret = text.find('|').unwrap();
            let plain = text.replacen('|', "", 1);
            let AtCaret::Edits(edits) = emphasis_at_caret(&plain, caret, emphasis) else {
                panic!("{text:?}");
            };
            assert_eq!(applied(&plain, &edits), after, "{text:?}");
        }
        for (text, emphasis) in [
            ("|", Strong),
            ("a |", Strong),
            ("word|", Strong),
            ("**|**", Italic),
            ("*|*", Strong),
        ] {
            let caret = text.find('|').unwrap();
            let plain = text.replacen('|', "", 1);
            let done = emphasis_at_caret(&plain, caret, emphasis);
            assert_eq!(done, AtCaret::Opens, "{text:?}");
        }
    }

    #[test]
    fn at_the_end_of_the_text_the_caret_steps_over_the_closing_marker() {
        let at = |caret| emphasis_at_caret("a **word** b", caret, Strong);
        assert_eq!(at(8), AtCaret::Goes(10));
        assert_eq!(at(9), AtCaret::Goes(10));
        assert_eq!(at(10), AtCaret::Goes(8));
        assert_eq!(at(11), AtCaret::Opens);
    }
}
