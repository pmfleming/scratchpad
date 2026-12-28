//! Links under the pointer: the address is shown, and Ctrl+click opens it.
use super::support::{Ed, char_index, glyph_left, glyph_right, metrics_guard, text_shapes};
use eframe::egui;

const CTRL: egui::Modifiers = egui::Modifiers {
    ctrl: true,
    command: true,
    ..egui::Modifiers::NONE
};

/// The middle of the char where `needle` starts.
fn on(ed: &mut Ed, needle: &str) -> egui::Pos2 {
    let index = char_index(&ed.text(), needle);
    let frame = ed.settle();
    let (_, left, middle) = glyph_left(&frame.galley, index);
    let right = glyph_right(&frame.galley, index);
    frame.origin + egui::vec2(f32::midpoint(left, right), middle)
}

fn opened(ed: &mut Ed, needle: &str, modifiers: egui::Modifiers) -> Option<String> {
    let pos = on(ed, needle);
    let frame = ed.click_with(pos, egui::PointerButton::Primary, modifiers);
    let commands = frame.output.platform_output.commands;
    commands.into_iter().find_map(|command| match command {
        egui::OutputCommand::OpenUrl(open) => Some(open.url),
        _ => None,
    })
}

/// All that is painted once the pointer has rested on `needle`.
fn hovered(ed: &mut Ed, needle: &str) -> String {
    let pos = on(ed, needle);
    let mut frame = ed.frame(vec![egui::Event::PointerMoved(pos)]);
    for _ in 0..90 {
        frame = ed.frame(Vec::new());
    }
    let texts = text_shapes(&frame.output);
    let texts = texts
        .iter()
        .skip(1)
        .map(|shape| shape.1.galley.text().to_owned());
    texts.collect::<Vec<_>>().join(" / ")
}

const TEXT: &str = "a [bcd](https://x.y/z) e\n<https://k.l> [q](r.md)\n`[s](https://t)`\n\n| u | v |\n|---|---|\n| w | [é](https://m.n) |\n";

#[test]
fn ctrl_click_opens_a_link_and_leaves_the_caret() {
    let _guard = metrics_guard();
    let mut ed = Ed::new(TEXT, true);
    ed.caret_at(0);
    for (needle, leads_to) in [
        ("cd]", Some("https://x.y/z")),
        ("x.y", Some("https://x.y/z")),
        ("k.l", Some("https://k.l")),
        ("é]", Some("https://m.n")),
    ] {
        assert_eq!(
            opened(&mut ed, needle, CTRL).as_deref(),
            leads_to,
            "{needle}"
        );
        assert_eq!(ed.cursor(), 0, "{needle}");
    }
    // Not a link, a file, code; and a click without the key.
    for (needle, modifiers) in [
        ("e\n", CTRL),
        ("q]", CTRL),
        ("s]", CTRL),
        ("w ", CTRL),
        ("cd]", egui::Modifiers::NONE),
        ("cd]", egui::Modifiers::SHIFT),
    ] {
        ed.caret_at(0);
        assert_eq!(opened(&mut ed, needle, modifiers), None, "{needle}");
        assert_ne!(ed.cursor(), 0, "{needle}");
    }
    let mut plain = Ed::new(TEXT, false);
    assert_eq!(opened(&mut plain, "cd]", CTRL), None);
}

#[test]
fn a_link_shows_where_it_leads_under_the_pointer() {
    let _guard = metrics_guard();
    let mut ed = Ed::new(TEXT, true);
    let shown = hovered(&mut ed, "cd]");
    assert!(shown.contains("https://x.y/z / Ctrl+click"), "{shown}");
    let shown = hovered(&mut ed, "q]");
    assert!(shown.contains("r.md") && !shown.contains("Ctrl"), "{shown}");
    let shown = hovered(&mut ed, "a [");
    assert!(!shown.contains("https"), "{shown}");
}
