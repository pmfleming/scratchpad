//! The formatting keys through the editor, with Markdown on.
use super::support::{Ed, metrics_guard};
use eframe::egui::{Key, Modifiers};

/// An editor over `text`, selected from `[` to `]` or with the caret at `|`.
fn editor(text: &str, markdown: bool) -> Ed {
    let find = |mark| {
        text.chars()
            .filter(|&ch| ch != '[')
            .position(|ch| ch == mark)
    };
    let start = text.chars().position(|ch| ch == '[');
    let mut ed = Ed::new(
        &text.replace(['[', ']', '|'], "").replace('¦', "|"),
        markdown,
    );
    ed.settle();
    match start {
        Some(start) => ed.select(start, find(']').unwrap()),
        None => ed.caret_at(find('|').unwrap()),
    }
    ed
}

/// Ctrl as Linux and Windows report it.
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};

fn shown(ed: &Ed) -> String {
    let selection = ed.selection();
    let mut text: Vec<char> = ed.text().replace('|', "¦").chars().collect();
    if selection.is_empty() {
        text.insert(selection.start, '|');
    } else {
        text.insert(selection.end, ']');
        text.insert(selection.start, '[');
    }
    text.into_iter().collect()
}

#[test]
fn a_formatting_key_is_one_undo_step_and_undone_by_the_same_key() {
    let _guard = metrics_guard();
    for (key, text, after) in [
        (Key::B, "a [word] b", "a **[word]** b"),
        (Key::I, "a [word] b", "a *[word]* b"),
        (
            Key::B,
            "- [one\n- two]\n\ntext",
            "- **[one**\n- **two]**\n\ntext",
        ),
        (Key::B, "[# head\ntext]", "[# **head**\n**text]**"),
        (Key::B, "wo|rd", "**wo|rd**"),
        (Key::B, "a |", "a **|**"),
        (Key::B, "é [漢😀] b", "é **[漢😀]** b"),
        (Key::B, "a `wo|rd` b", "a **`wo|rd`** b"),
        (
            Key::I,
            "¦ a ¦ b ¦\n¦---¦---¦\n¦ [c] ¦ d ¦",
            "¦ a ¦ b ¦\n¦---¦---¦\n¦ *[c]* ¦ d ¦",
        ),
    ] {
        let mut ed = editor(text, true);
        let depth = ed.undo_depth();
        ed.press_with(key, CTRL);
        assert_eq!(shown(&ed), after, "{text:?}");
        assert_eq!(ed.undo_depth(), depth + 1, "{text:?}");
        ed.press_with(key, CTRL);
        assert_eq!(shown(&ed), text, "back from {after:?}");
    }
}

#[test]
fn typing_goes_on_past_the_closing_marker() {
    let _guard = metrics_guard();
    let mut ed = editor("a |", true);
    ed.press_with(Key::B, CTRL);
    ed.type_text("word");
    ed.press_with(Key::B, CTRL);
    ed.type_text(" b");
    assert_eq!(shown(&ed), "a **word** b|");
}

#[test]
fn the_link_key_goes_to_what_is_missing() {
    let _guard = metrics_guard();
    for (text, after) in [
        ("a [word] b", "a <word>(|) b"),
        ("a wo|rd b", "a <word>(|) b"),
        ("a | b", "a <|>() b"),
        ("[https://a.b]", "<|>(https://a.b)"),
        ("[https://a.b/c)]", "<|>(https://a.b/c%29)"),
        ("a `wo|rd` b", "a `wo|rd` b"),
    ] {
        let mut ed = editor(text, true);
        ed.press_with(Key::K, CTRL);
        let shown = shown(&ed).replace('[', "<").replace(']', ">");
        assert_eq!(shown, after, "{text:?}");
    }
}

#[test]
fn a_link_is_kept_whole() {
    let _guard = metrics_guard();
    let ed = |text: &str, select: &str, key| {
        let mut ed = Ed::new(text, true);
        ed.settle();
        let start = text[..text.find(select).unwrap()].chars().count();
        ed.select(start, start + select.chars().count());
        if select == "caret" {
            ed.caret_at(start + 1);
        }
        ed.press_with(key, CTRL);
        let selected: String = ed.text().chars().skip(ed.selection().start).collect();
        let selected = selected
            .chars()
            .take(ed.selection().len())
            .collect::<String>();
        (ed.text(), selected)
    };
    let link = "é [one two](https://a.b/c) d";
    for (text, select, key, after, selected) in [
        (
            link,
            "a.b",
            Key::B,
            "é **[one two](https://a.b/c)** d",
            "a.b",
        ),
        (
            link,
            "two",
            Key::B,
            "é [one **two**](https://a.b/c) d",
            "two",
        ),
        (link, "two", Key::K, link, "https://a.b/c"),
        (link, "a.b", Key::K, link, "https://a.b/c"),
        (link, "é [one", Key::K, link, "é [one"),
        (
            "see https://caret.b/c",
            "caret",
            Key::I,
            "see *https://caret.b/c*",
            "",
        ),
        (
            "see https://a.b/c",
            "a.b",
            Key::K,
            "see https://a.b/c",
            "a.b",
        ),
    ] {
        assert_eq!(
            ed(text, select, key),
            (after.into(), selected.into()),
            "{text} {select}"
        );
    }
}

#[test]
fn the_keys_leave_code_table_structure_and_plain_text_alone() {
    let _guard = metrics_guard();
    for (text, markdown) in [
        ("```\n[word]\n```", true),
        ("¦ [a ¦ b] ¦\n¦---¦---¦\n¦ c ¦ d ¦", true),
        ("a [   ] b", true),
        ("a [word] b", false),
        ("x\n|", false),
        // Drawn as code, for its indentation.
        ("x\n\n    [word]", true),
        // Between a backslash and its pipe, in a cell.
        ("¦ a ¦ b ¦\n¦---¦---¦\n¦ a\\|¦b ¦ c ¦", true),
        ("¦ a ¦ b ¦\n¦---¦---¦\n¦ [a\\]¦b ¦ c ¦", true),
    ] {
        for key in [Key::B, Key::I, Key::K] {
            let mut ed = editor(text, markdown);
            let depth = ed.undo_depth();
            ed.press_with(key, CTRL);
            assert_eq!(shown(&ed), text);
            assert_eq!(ed.undo_depth(), depth);
        }
    }
}

#[test]
fn an_address_pasted_over_text_makes_a_link_of_it() {
    let _guard = metrics_guard();
    let paste = |text: &str, pasted: &str| {
        let mut ed = editor(text, true);
        let depth = ed.undo_depth();
        ed.send(vec![eframe::egui::Event::Paste(pasted.to_owned())]);
        assert_eq!(ed.undo_depth(), depth + 1);
        shown(&ed).replace('[', "<").replace(']', ">")
    };
    let to = "https://a.b/c";
    for (text, after) in [
        ("a [word] b", "a <word>(https://a.b/c)| b"),
        ("a[ two words ]b", "a <two words>(https://a.b/c)| b"),
        (
            "¦ a ¦ b ¦\n¦---¦---¦\n¦ [c] ¦ d ¦",
            "¦ a ¦ b ¦\n¦---¦---¦\n¦ <c>(https://a.b/c)| ¦ d ¦",
        ),
        // Pasted as it is.
        ("a | b", "a https://a.b/c| b"),
        ("[one\ntwo]", "https://a.b/c|"),
        ("[```\ncode\n```\ntwo]", "https://a.b/c|"),
        ("[one\n]two", "https://a.b/c|two"),
        ("[https://old.org]", "https://a.b/c|"),
        ("a `[word]` b", "a `https://a.b/c|` b"),
        ("see https://o.[ld]/x", "see https://o.https://a.b/c|/x"),
        ("```\n[word]\n```", "```\nhttps://a.b/c|\n```"),
    ] {
        assert_eq!(paste(text, to), after, "{text:?}");
    }
    assert_eq!(
        paste("a [word] b", "https://a.b\n"),
        "a <word>(https://a.b)| b"
    );
    assert_eq!(paste("a [word] b", "not an address"), "a not an address| b");
    let mut plain = editor("a [word] b", false);
    plain.send(vec![eframe::egui::Event::Paste(to.to_owned())]);
    assert_eq!(plain.text(), "a https://a.b/c b");
}

#[test]
fn a_key_that_only_moves_the_caret_is_no_edit() {
    let _guard = metrics_guard();
    for (text, caret, key) in [("[a](https://b.c)", 1, Key::K), ("**word**", 6, Key::B)] {
        let mut ed = Ed::new(text, true);
        ed.settle();
        ed.caret_at(caret);
        ed.buffer.is_dirty = false;
        let before = ed.text();
        ed.press_with(key, CTRL);
        assert_eq!(ed.text(), before);
        assert!(!ed.buffer.is_dirty, "{text:?}");
    }
}

#[test]
fn typing_after_a_new_item_or_a_marker_is_undone_on_its_own() {
    let _guard = metrics_guard();
    let undone = |mut ed: Ed| {
        ed.type_text("b");
        ed.type_text("c");
        ed.buffer.document_mut().undo_last_operation();
        ed.text()
    };
    let mut ed = editor("- a|", true);
    ed.press(&[Key::Enter]);
    assert_eq!(undone(ed), "- a\n- ");
    let mut ed = editor("a |", true);
    ed.press_with(Key::B, CTRL);
    assert_eq!(undone(ed), "a ****");
}

#[test]
fn undoing_a_formatting_key_keeps_what_was_typed_before_it() {
    let _guard = metrics_guard();
    for key in [Key::B, Key::I, Key::K] {
        let mut ed = editor("say |", true);
        for letter in ["h", "i", " "] {
            ed.type_text(letter);
        }
        ed.press_with(key, CTRL);
        assert_ne!(ed.text(), "say hi ");
        ed.press_with(Key::Z, CTRL);
        assert_eq!(ed.text(), "say hi ");
    }
}
