//! Enter and Tab in lists, quotes, code and plain text, with Markdown on.
use super::support::{Ed, metrics_guard};
use eframe::egui::{Key, Modifiers};

/// An editor over `text`, the caret where `|` is.
fn editor(text: &str, markdown: bool) -> Ed {
    let caret = text.chars().position(|ch| ch == '|').unwrap();
    let mut ed = Ed::new(&text.replacen('|', "", 1), markdown);
    ed.spaces = Some(4);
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
        // An empty item goes one level out.
        ("- a\n    - |", "- a\n- |"),
        ("- a\n  1. b\n     - |\n", "- a\n  1. b\n  - |\n"),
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

#[test]
fn tab_puts_an_item_under_the_one_above_and_shift_tab_back() {
    let _guard = metrics_guard();
    for (text, nested) in [
        // By the setting (4 columns), where Markdown takes that for nested.
        ("- a\n- b|", "- a\n    - b|"),
        ("- a\n- |", "- a\n    - |"),
        ("1. a\n2. b|c", "1. a\n    2. b|c"),
        ("- a\n|- b", "- a\n    |- b"),
        ("100. a\n101. b|", "100. a\n     101. b|"),
        ("- a\n    - b\n    - c|", "- a\n    - b\n        - c|"),
        ("- a\r\n- b|\r\n", "- a\r\n    - b|\r\n"),
    ] {
        let mut ed = editor(text, true);
        let depth = ed.undo_depth();
        ed.press(&[Key::Tab]);
        assert_eq!(shown(&ed), nested, "{text:?}");
        assert_eq!(ed.undo_depth(), depth + 1);
        ed.press_with(Key::Tab, Modifiers::SHIFT);
        assert_eq!(shown(&ed), text, "back from {nested:?}");
    }
}

#[test]
fn selected_items_move_by_one_step_and_no_farther_than_the_edge() {
    let _guard = metrics_guard();
    let list = "- a\n- b\n  - c\n\n  ```\n  code\n  ```\n\n- d\ntext";
    let mut ed = editor(&format!("|{list}"), true);
    let end = list.find("text").unwrap();
    ed.select(4, end);
    ed.press(&[Key::Tab]);
    let nested = "- a\n    - b\n      - c\n\n      ```\n      code\n      ```\n\n    - d\ntext";
    assert_eq!(ed.text(), nested);
    assert_eq!(ed.selection(), 8..nested.find("text").unwrap());
    ed.press_with(Key::Tab, Modifiers::SHIFT);
    assert_eq!(ed.text(), list);
    // As the app does in the background after the fence lines changed.
    ed.set_markdown(true);
    ed.press_with(Key::Tab, Modifiers::SHIFT);
    assert_eq!(ed.text(), list, "the shallowest item is at the edge");
}

#[test]
fn tabs_in_a_code_block_stay_tabs_when_its_item_moves() {
    let _guard = metrics_guard();
    let list = "- a\n- b\n  ```make\n  all:\n  \tcc a.c\n  \t  \tb.c\n  ```\ntext";
    let mut ed = editor(&format!("|{list}"), true);
    let depth = ed.undo_depth();
    ed.select(4, list.find("text").unwrap());
    ed.press(&[Key::Tab]);
    let block = "      ```make\n      all:\n      \tcc a.c\n      \t  \tb.c\n      ```";
    assert_eq!(ed.text(), format!("- a\n    - b\n{block}\ntext"));
    assert_eq!(ed.undo_depth(), depth + 1);
    // As the app does in the background after the fence lines changed.
    ed.set_markdown(true);
    ed.press_with(Key::Tab, Modifiers::SHIFT);
    assert_eq!(ed.text(), list);
}

#[test]
fn tab_outside_of_list_items_is_the_plain_one() {
    let _guard = metrics_guard();
    for (text, after) in [
        ("a|", "a   |"),
        ("```\n- a|\n```", "```\n- a |\n```"),
        ("> - a|", "> - a   |"),
        ("* * *|", "* * *   |"),
        // Nothing is above it to go under.
        ("- a|\n- b", "- a|\n- b"),
        ("- a\n  - b\n\ntext\n\n- c|", "- a\n  - b\n\ntext\n\n- c|"),
        ("- a\n    - b|", "- a\n    - b|"),
    ] {
        let mut ed = editor(text, true);
        ed.press(&[Key::Tab]);
        assert_eq!(shown(&ed), after, "{text:?}");
    }
    let mut ed = editor("- a|", false);
    ed.press(&[Key::Tab]);
    assert_eq!(shown(&ed), "- a |");
    let mut ed = editor("|- a\ntext", true);
    ed.select(0, 8);
    ed.press(&[Key::Tab]);
    assert_eq!(ed.text(), "    - a\n    text", "text is no part of a list");
}

#[test]
fn the_step_follows_the_settings_as_far_as_markdown_does() {
    let _guard = metrics_guard();
    for (spaces, text, nested) in [
        (Some(2), "- a\n- b|", "- a\n  - b|"),
        (Some(2), "1. a\n2. b|", "1. a\n   2. b|"),
        (Some(8), "- a\n- b|", "- a\n     - b|"),
        (None, "- a\n- b|", "- a\n\t- b|"),
        (None, "- a\n\t- b\n\t- c|", "- a\n\t- b\n\t\t- c|"),
        (Some(4), "- a\n\t- b\n\t- c|", "- a\n\t- b\n\t\t- c|"),
    ] {
        let mut ed = editor(text, true);
        ed.spaces = spaces;
        ed.press(&[Key::Tab]);
        assert_eq!(shown(&ed), nested, "{spaces:?} {text:?}");
        ed.press_with(Key::Tab, Modifiers::SHIFT);
        assert_eq!(shown(&ed), text, "{spaces:?} back from {nested:?}");
    }
    // A tab is one step out, however few columns the setting has.
    let mut ed = editor("\t- b|", true);
    ed.spaces = None;
    ed.press_with(Key::Tab, Modifiers::SHIFT);
    assert_eq!(shown(&ed), "- b|");
}

#[test]
fn tab_reports_an_edit_only_when_the_text_changes() {
    let _guard = metrics_guard();
    for (text, shift, after) in [
        ("    hello|", true, "hello|"),
        ("|    hello", true, "|hello"),
        ("hello|", true, "hello|"),
        ("- a\n    - b|", true, "- a\n- b|"),
        ("- a|", true, "- a|"),
        ("- a|", false, "- a|"),
        ("- a\n- b|", false, "- a\n    - b|"),
    ] {
        for markdown in [false, true] {
            if !markdown && text.starts_with('-') {
                continue;
            }
            let mut ed = editor(text, markdown);
            let modifiers = if shift {
                Modifiers::SHIFT
            } else {
                Modifiers::NONE
            };
            let frame = ed.frame(vec![super::support::key_event(Key::Tab, modifiers)]);
            assert_eq!(shown(&ed), after, "{text:?}");
            assert_eq!(frame.changed, text != after, "{text:?}");
        }
    }
}
