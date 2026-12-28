//! Reading width: a tab's text as a column in the middle of its pane.
use super::scroll_end_tests::{LAST, Pane};
use crate::app::app_state::settings_controller::set_word_wrap;
use crate::app::app_state::test_support::Painted;
use crate::app::app_state::workspace::editing::toggle_active_tab_reading_width;
use eframe::egui;
use std::fmt::Write as _;

fn text(lines: usize) -> String {
    let mut text = String::new();
    for line in 0..lines {
        let _ = writeln!(text, "line {line} {}", "words that wrap ".repeat(20));
    }
    text + LAST
}

/// Where the laid-out text starts and how wide its widest row is, the number
/// of its first line in the pane, and the left edge of the line numbers.
fn drawn(pane: &Pane) -> (f32, f32, String, Option<f32>) {
    let painted = Painted::of(&pane.harness.output().shapes);
    let of_text = |text: &&(egui::Rect, egui::epaint::TextShape)| {
        text.1.galley.text().contains("words that wrap")
    };
    let (_, shape) = painted.texts.iter().find(of_text).unwrap();
    let left = shape.pos.x + shape.galley.rect.left();
    let top = pane.rect().top();
    let first =
        shape.galley.rows.iter().find(|row| {
            row.text().starts_with("line ") && shape.pos.y + row.rect().center().y > top
        });
    let words = first.unwrap().text();
    let first = words.split(' ').nth(1).unwrap().to_owned();
    let numbers = painted.texts.iter().filter(|(_, text)| {
        let number = text.galley.text();
        !number.is_empty()
            && number.chars().all(|ch| ch.is_ascii_digit())
            && pane.rect().contains(text.pos)
    });
    let numbers = numbers.map(|(_, text)| text.pos.x).min_by(f32::total_cmp);
    (left, shape.galley.rect.width(), first, numbers)
}

fn toggle(pane: &mut Pane) {
    toggle_active_tab_reading_width(pane.harness.state_mut());
    pane.harness.run_steps(5);
}

#[test]
fn the_text_is_a_column_in_the_middle_of_the_pane() {
    for line_numbers in [false, true] {
        let mut pane = Pane::new(&text(200), line_numbers);
        let (full_left, full_width, ..) = drawn(&pane);
        toggle(&mut pane);
        let (left, width, _, numbers) = drawn(&pane);
        assert!(width < full_width && left > full_left, "{left} {width}");
        let middle = left + width / 2.0;
        // The last word of a row leaves some room.
        assert!((pane.rect().center().x - middle).abs() < 40.0, "{middle}");
        if let Some(numbers) = numbers {
            assert!(line_numbers && left - numbers < 60.0, "{left} {numbers}");
        }
        pane.wheel_to_the_end(400.0, "reading width");
        pane.assert_scrolled_out("reading width");
        toggle(&mut pane);
        let (left, width, ..) = drawn(&pane);
        assert!(
            left == full_left && (width - full_width).abs() < 40.0,
            "{left} {width}"
        );
    }
}

#[test]
fn the_text_in_view_stays_there() {
    let mut pane = Pane::new(&text(300), false);
    pane.point_at(pane.rect().center());
    for _ in 0..6 {
        pane.wheel(-500.0);
    }
    pane.harness.run_steps(5);
    let (_, _, before, _) = drawn(&pane);
    assert_ne!(before, "0");
    for _ in 0..2 {
        toggle(&mut pane);
        let (_, _, after, _) = drawn(&pane);
        let lines = |line: &str| line.parse::<i64>().unwrap();
        assert!(
            (lines(&before) - lines(&after)).abs() <= 1,
            "{before} {after}"
        );
        pane.assert_holds_still("after the switch");
    }
}

#[test]
fn a_click_beside_the_column_is_on_the_line_next_to_it() {
    let mut pane = Pane::new("first line\nsecond line\nthird line", false);
    toggle(&mut pane);
    let y = pane.rect().top() + pane.row_height() * 1.5;
    for (x, caret) in [
        (pane.rect().left() + 8.0, 11),
        (pane.rect().right() - 60.0, 22),
    ] {
        let at = egui::pos2(x, y);
        pane.point_at(at);
        pane.button(at, true);
        pane.button(at, false);
        pane.harness.run_steps(2);
        let cursor = pane.view().cursor_range.unwrap();
        assert_eq!(cursor.sorted_indices(), (caret, caret), "at {x}");
    }
}

#[test]
fn it_needs_word_wrap() {
    let mut pane = Pane::new(&text(20), false);
    toggle(&mut pane);
    set_word_wrap(pane.harness.state_mut(), false);
    pane.harness.run_steps(5);
    let (left, ..) = drawn(&pane);
    assert!(left - pane.rect().left() < 40.0, "{left}");
    toggle(&mut pane);
    let tab = pane.harness.state().tab_manager.active_tab().unwrap();
    assert!(tab.layout.reading_width());
}
