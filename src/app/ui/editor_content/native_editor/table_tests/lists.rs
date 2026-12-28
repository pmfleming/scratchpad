//! Enter in lists, quotes, code and plain text, with Markdown on.
use super::support::{Ed, metrics_guard};
use eframe::egui::{Key, Modifiers};

/// An editor over `text`, the caret where `|` is.
fn editor(text: &str, markdown: bool) -> Ed {
    let caret = text.chars().position(|ch| ch == '|').unwrap();
    let mut ed = Ed::new(&text.replacen('|', "", 1), markdown);
    ed.settle();
    ed.caret_at(caret);
    ed
}

/// The text with a `|` where the caret is.
fn shown(ed: &Ed) -> String {
    let text: Vec<char> = ed.text().chars().collect();
    let (before, after) = text.split_at(ed.cursor());
    format!("{}|{}", String::from_iter(before), String::from_iter(after))
}

#[test]
fn enter_goes_on_with_the_line_as_one_undo_step() {
    let _guard = metrics_guard();
    for (text, after) in [
        ("- a|", "- a\n- |"),
        ("- one|two", "- one\n- |two"),
        ("1. a\n2. b|\n\ntext", "1. a\n2. b\n3. |\n\ntext"),
        ("- [x] a|", "- [x] a\n- [ ] |"),
        ("> a|", "> a\n> |"),
        ("- a\n  - b|", "- a\n  - b\n  - |"),
        ("- a\n- |", "- a\n|"),
        ("- a\n- |b", "- a\n- \n- |b"),
        ("text\n1986. A year|", "text\n1986. A year\n|"),
        ("  text|", "  text\n  |"),
        ("  |  text", "  \n  |  text"),
        // Code, its fences included, and in a list.
        ("```\n- a|\n```", "```\n- a\n|\n```"),
        ("```\n  - a|", "```\n  - a\n  |"),
        ("- a\n  ```\n  - b|\n  ```", "- a\n  ```\n  - b\n  |\n  ```"),
        ("- a\r\n- b|\r\n", "- a\r\n- b\r\n- |\r\n"),
        ("- a\r\n- |\r\n", "- a\r\n|\r\n"),
    ] {
        let mut ed = editor(text, true);
        let depth = ed.undo_depth();
        ed.press(&[Key::Enter]);
        assert_eq!(shown(&ed), after, "{text:?}");
        assert_eq!(ed.undo_depth(), depth + 1);
        ed.press_with(Key::Z, Modifiers::COMMAND);
        assert_eq!(shown(&ed), text);
    }
}

#[test]
fn enter_replaces_the_selection_and_leaves_no_list_for_it() {
    let _guard = metrics_guard();
    let mut ed = editor("- |abc", true);
    ed.select(5, 2);
    ed.press(&[Key::Enter]);
    assert_eq!(shown(&ed), "- \n- |");
}

#[test]
fn a_list_goes_on_however_fast_it_is_typed() {
    let _guard = metrics_guard();
    let mut ed = editor("text\n\n|", true);
    let typed = |text: &str| eframe::egui::Event::Text(text.to_owned());
    let enter = || super::support::key_event(Key::Enter, Modifiers::NONE);
    ed.frame(vec![
        typed("- a"),
        enter(),
        typed("b"),
        enter(),
        enter(),
        typed("end"),
    ]);
    assert_eq!(shown(&ed), "text\n\n- a\n- b\nend|");
    ed.frame(vec![
        typed("\n"),
        enter(),
        typed("```"),
        enter(),
        typed("- c"),
        enter(),
    ]);
    assert_eq!(shown(&ed), "text\n\n- a\n- b\nend\n```\n- c\n|");
}

#[test]
fn without_markdown_and_with_shift_there_are_no_lists() {
    let _guard = metrics_guard();
    let mut plain = editor("  - a|", false);
    plain.press(&[Key::Enter]);
    assert_eq!(shown(&plain), "  - a\n  |");
    let mut ed = editor("  - a|", true);
    ed.press_with(Key::Enter, Modifiers::SHIFT);
    assert_eq!(shown(&ed), "  - a\n|");
}
