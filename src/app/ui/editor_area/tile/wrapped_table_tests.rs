//! Scrolling a file whose tables are wrapped to the view: what is on screen
//! moves as far as the wheel says through lines taller than a row, or than
//! the view, and the end of the file and the caret are found as in any text.
use super::scroll_end_tests::{LAST, Pane};
use crate::app::app_state::test_support::Painted;
use crate::app::app_state::workspace::zoom;
use crate::app::domain::markdown::FenceIndexStatus;
use eframe::egui;
use std::fmt::Write as _;

/// A table with one row of `words` words, between short ones.
fn table(name: &str, words: usize) -> String {
    let mut long = String::new();
    for word in 0..words {
        let _ = write!(long, "{name}{word} ");
    }
    format!(
        "| Key | Text |\n|---|---|\n| short | {name} row |\n| long | {long}|\n| more | text |\n"
    )
}

/// `count` words, no two alike.
fn words(name: &str, count: usize) -> String {
    (0..count).fold(String::new(), |mut text, word| {
        let _ = write!(text, "{name}{word}word ");
        text
    })
}

fn lines(count: usize, name: &str) -> String {
    (0..count).fold(String::new(), |mut text, line| {
        let _ = writeln!(text, "{name} {line}");
        text
    })
}

/// Files with their wrapped tables' header lines.
fn texts() -> [(&'static str, String, Vec<usize>); 5] {
    let tall = table("w", 900);
    let wrapped = table("w", 90);
    let many = (0..12).fold(String::new(), |many, index| {
        let name = format!("t{index}w");
        format!("{many}{}\nbetween {name}\n\n", table(&name, 90))
    });
    [
        (
            "taller than the view, in the middle",
            format!(
                "{}\n{tall}\n{}{LAST}",
                lines(40, "above"),
                lines(60, "below")
            ),
            vec![41],
        ),
        (
            "at the end",
            format!("{}\n{wrapped}\n{LAST}", lines(60, "above")),
            vec![61],
        ),
        (
            "taller than the view, at the end",
            format!("{}\n{tall}\n{LAST}", lines(60, "above")),
            vec![61],
        ),
        ("few lines", format!("{tall}\n{LAST}"), vec![0]),
        (
            "many",
            many + LAST,
            (0..12).map(|index| index * 8).collect(),
        ),
    ]
}

/// Runs frames until the fence index is complete.
fn wait_for_fences(pane: &mut Pane) {
    let id = pane.view().buffer_id;
    let started = std::time::Instant::now();
    loop {
        let app = pane.harness.state_mut();
        let index = app.markdown_fence_index(id);
        if index.is_some_and(|index| index.status() == FenceIndexStatus::Complete) {
            break;
        }
        assert!(started.elapsed().as_secs() < 20, "the fence index finished");
        let _ = app.wait_for_background_io_idle_timeout(std::time::Duration::from_millis(50));
        pane.harness.run_steps(1);
    }
}

fn wrapped_pane(text: &str, tables: &[usize]) -> Pane {
    let mut pane = Pane::new(text, true);
    let id = pane.view().buffer_id;
    wait_for_fences(&mut pane);
    let app = pane.harness.state_mut();
    let fences = app.state.background_io.markdown_fences.get_mut(id).unwrap();
    for line in tables {
        let views = fences.views_mut();
        views.set_wrap(*line, true);
        if text.contains("w800 ") {
            // Taller than the view.
            views.set_widths(*line, 2, [(1, Some(0.4))]);
        }
    }
    pane.harness.run_steps(4);
    pane
}

/// Screen y of every painted row of the editor's text, by its text. Rows
/// that are not one of a kind are left out.
fn rows(pane: &Pane) -> std::collections::HashMap<String, f32> {
    let painted = Painted::of(&pane.harness.output().shapes);
    let mut rows = std::collections::HashMap::new();
    let mut twice = Vec::new();
    let editor = painted
        .texts
        .iter()
        .max_by_key(|(_, text)| text.galley.rows.len());
    if let Some((_, text)) = editor {
        for row in &text.galley.rows {
            let words = row.text();
            if words.trim().len() < 4 {
                continue;
            }
            if rows
                .insert(words.clone(), text.pos.y + row.min_y())
                .is_some()
            {
                twice.push(words);
            }
        }
    }
    for words in twice {
        rows.remove(&words);
    }
    rows
}

#[test]
fn the_wheel_moves_the_text_as_far_as_it_says() {
    for (name, text, tables) in texts() {
        for step in [-13.0, 60.0, -60.0] {
            let mut pane = wrapped_pane(&text, &tables);
            pane.point_at(pane.rect().center());
            if step < 0.0 {
                pane.wheel_to_the_end(400.0, name);
            } else {
                pane.wheel(-30.0);
            }
            pane.harness.run_steps(20);
            let mut moved = 0.0;
            for frame in 0..40 {
                let before = rows(&pane);
                pane.wheel(-step);
                pane.harness.run_steps(6);
                let after = rows(&pane);
                let mut distances: Vec<f32> = before
                    .iter()
                    .filter_map(|(row, y)| Some(y - after.get(row)?))
                    .collect();
                distances.sort_by(f32::total_cmp);
                let (Some(least), Some(most)) = (distances.first(), distances.last()) else {
                    panic!("{name}, {step}, frame {frame}: nothing in common");
                };
                assert!(
                    most - least < 1.5,
                    "{name}, {step}, {frame}: {least} to {most}"
                );
                if least.abs() < 0.5 {
                    break; // The end.
                }
                let at_an_end = (least.abs() - step.abs()) < -1.5;
                assert!(
                    (least - step).abs() < 1.5 || at_an_end,
                    "{name}, {step}, frame {frame}: moved {least}"
                );
                moved += least.abs();
            }
            assert!(moved > 300.0, "{name}, {step}: {moved}");
        }
    }
}

#[test]
fn the_wheel_stops_three_rows_below_a_wrapped_table() {
    for (name, text, tables) in texts() {
        for step in [90.0, 900.0] {
            let context = format!("{name}, {step} a frame");
            let mut pane = wrapped_pane(&text, &tables);
            pane.wheel_to_the_end(step, &context);
            pane.assert_scrolled_out(&context);
            for _ in 0..12 {
                pane.wheel(150.0);
            }
            pane.wheel_to_the_end(step, &context);
            pane.assert_scrolled_out(&context);
            pane.assert_holds_still(&context);
        }
    }
}

#[test]
fn a_scrollbar_reaches_the_end_of_a_wrapped_table() {
    for (name, text, tables) in texts() {
        let mut pane = wrapped_pane(&text, &tables);
        let rect = pane.rect();
        let x = rect.right() + 3.0;
        let mut at = egui::pos2(x, rect.top() + 6.0);
        pane.point_at(at);
        pane.button(at, true);
        for step in 1..=20 {
            at.y = rect.top() + rect.height() * step as f32 / 20.0;
            pane.point_at(at);
            pane.harness.run_steps(4);
            pane.assert_holds_still(&format!("{name}, step {step}"));
            pane.assert_not_past_the_end(name);
        }
        pane.point_at(egui::pos2(x, rect.bottom() + 40.0));
        pane.harness.run_steps(4);
        pane.assert_scrolled_out(name);
    }
}

fn caret_in_view(pane: &Pane, context: &str) {
    let ime = pane.harness.output().platform_output.ime;
    let Some(ime) = ime else {
        return; // Published only when it moved.
    };
    let caret = ime.cursor_rect.center();
    let view = pane.rect().expand(1.0);
    assert!(
        view.y_range().contains(caret.y),
        "{context}: caret {caret} outside {view}"
    );
}

/// The caret stays in view on its way through, and jumps are followed.
#[test]
fn the_caret_is_revealed_in_and_past_a_wrapped_table() {
    for (name, text, tables) in texts() {
        let mut pane = wrapped_pane(&text, &tables);
        let at = pane.rect().center();
        pane.point_at(at);
        pane.button(at, true);
        pane.button(at, false);
        for (jump, reveal) in [(egui::Key::End, true), (egui::Key::Home, true)] {
            pane.key(jump, egui::Modifiers::COMMAND);
            pane.harness.run_steps(5);
            if jump == egui::Key::End && reveal {
                pane.assert_at_the_end(name);
            }
        }
        for (key, count) in [(egui::Key::ArrowDown, 160), (egui::Key::ArrowUp, 160)] {
            for press in 0..count {
                pane.key(key, egui::Modifiers::NONE);
                pane.harness.run_steps(1);
                caret_in_view(&pane, &format!("{name}, {key:?} {press}"));
            }
        }
        for (key, count) in [(egui::Key::PageDown, 20), (egui::Key::PageUp, 20)] {
            for press in 0..count {
                pane.key(key, egui::Modifiers::NONE);
                pane.harness.run_steps(1);
                caret_in_view(&pane, &format!("{name}, {key:?} {press}"));
            }
            if key == egui::Key::PageDown {
                pane.assert_at_the_end(name);
            }
        }
    }
}

/// Holding a column's line at the view's edge scrolls nothing, as holding a
/// selection there does.
#[test]
fn a_held_column_line_does_not_scroll_the_view() {
    let mut text = String::from("| a | b |\n|---|---|\n");
    for row in 0..200 {
        let _ = writeln!(text, "| row {row} | {row} |");
    }
    let mut pane = wrapped_pane(&text, &[0]);
    pane.wheel(-200.0);
    pane.harness.run_steps(20);
    let parts = pane.view().drawn_grids.as_ref().unwrap().1.clone();
    let line = parts.tables[0].line_x(1).unwrap();
    let editor = pane.harness.output().shapes.iter().find_map(|shape| {
        let egui::Shape::Text(text) = &shape.shape else {
            return None;
        };
        (text.galley.rows.len() > 5).then_some(text.pos.x)
    });
    let rect = pane.rect();
    let at = |x: f32, y: f32| egui::pos2(editor.unwrap() + line + x, y);
    let top = pane.harness.state().tab_manager.active_tab().unwrap();
    let top = top.active_buffer();
    let offset = pane.view().editor_pixel_offset_resolved(top).y;
    pane.point_at(at(0.0, rect.center().y));
    pane.button(at(0.0, rect.center().y), true);
    for step in 0..30 {
        pane.point_at(at(step as f32, rect.bottom() - 1.0));
    }
    pane.button(at(30.0, rect.bottom() - 1.0), false);
    let app = pane.harness.state();
    let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
    let now = pane.view().editor_pixel_offset_resolved(buffer).y;
    assert!((now - offset).abs() < 0.5, "from {offset} to {now}");
    let id = buffer.id;
    let app = pane.harness.state_mut();
    let fences = app.state.background_io.markdown_fences.get_mut(id).unwrap();
    let view = fences.views().get(0).unwrap();
    let resized = view.widths(2).iter().any(Option::is_some);
    assert!(resized, "the column was resized");
}

/// The line numbers on screen, with their y.
fn numbers(pane: &Pane) -> Vec<(usize, f32)> {
    let view = pane.rect();
    let painted = Painted::of(&pane.harness.output().shapes);
    let numbers = painted.texts.iter().filter_map(|(_, text)| {
        let number = text.galley.text().parse().ok()?;
        view.y_range()
            .contains(text.pos.y)
            .then_some((number, text.pos.y))
    });
    numbers.collect()
}

/// A wrapped line is one line: it has one number, beside its first row, and
/// the line below it has the next, in every frame of a scroll through it.
#[test]
fn wrapping_adds_no_line_numbers() {
    let text = format!("above 1\n\n{}\n{}", table("w", 90), lines(60, "below"));
    let firsts = [
        (1, "above 1"),
        (3, "Key"),
        (5, "short"),
        (6, "long"),
        (7, "more"),
        (9, "below 0"),
    ];
    let mut pane = wrapped_pane(&text, &[2]);
    let shown = numbers(&pane);
    let expected: Vec<usize> = [1, 2, 3]
        .into_iter()
        .chain(5..5 + shown.len() - 3)
        .collect();
    let found: Vec<usize> = shown.iter().map(|(number, _)| *number).collect();
    assert_eq!(found, expected, "one for each line, none for the delimiter");
    pane.point_at(pane.rect().center());
    for frame in 0..40 {
        pane.wheel(-11.0);
        let painted = Painted::of(&pane.harness.output().shapes);
        let editor = painted.texts.iter().map(|(_, text)| text);
        let editor = editor.max_by_key(|text| text.galley.rows.len()).unwrap();
        for (number, y) in numbers(&pane) {
            let Some((_, start)) = firsts.iter().find(|(line, _)| *line == number) else {
                continue;
            };
            let mut rows = editor.galley.rows.iter();
            let row = rows.find(|row| row.text().trim_start_matches(['|', ' ']).starts_with(start));
            let top = editor.pos.y + row.unwrap().min_y();
            assert!(
                (top - y).abs() < 1.5,
                "frame {frame}: {number} at {y}, not {top}"
            );
        }
    }
}

/// Without word wrap, text that makes a cell taller than the view keeps the
/// caret in view, as typing in wrapped text does.
#[test]
fn typing_in_a_narrow_column_keeps_the_caret_in_view() {
    let text = format!(
        "{}\n| a | b |\n|---|---|\n| c | d |\n\nend\n",
        lines(5, "above")
    );
    let mut pane = wrapped_pane(&text, &[]);
    let app = pane.harness.state_mut();
    crate::app::app_state::settings_controller::set_word_wrap(app, false);
    let id = app.tab_manager.active_tab().unwrap().active_buffer().id;
    let fences = app.state.background_io.markdown_fences.get_mut(id).unwrap();
    fences.views_mut().set_widths(6, 2, [(0, Some(0.15))]);
    pane.harness.run_steps(4);
    let at = pane.rect().min + egui::vec2(60.0, pane.row_height() * 7.5);
    pane.point_at(at);
    pane.button(at, true);
    pane.button(at, false);
    pane.frame(egui::Event::Paste("pasted words ".repeat(120)));
    pane.harness.run_steps(8);
    let app = pane.harness.state();
    let buffer = app.tab_manager.active_tab().unwrap().active_buffer();
    assert!(
        buffer
            .document()
            .piece_tree()
            .extract_text()
            .contains("pasted")
    );
    let offset = pane.view().editor_pixel_offset_resolved(buffer).y;
    assert!(offset > pane.row_height(), "scrolled to it: {offset}");
    let grids = pane.view().drawn_grids.as_ref().unwrap();
    assert!(grids.1.tall_lines[0].extra > pane.rect().height());
    pane.frame(egui::Event::Text("x".into()));
    pane.harness.run_steps(3);
    caret_in_view(&pane, "typed");
}

/// How tables are shown is kept while Markdown is off, also in a text that is
/// edited meanwhile.
#[test]
fn markdown_switched_off_and_on_keeps_how_tables_are_shown() {
    let text = format!("{}\n{}\n", table("w", 90), LAST);
    for edited in [false, true] {
        let mut pane = wrapped_pane(&text, &[0]);
        let id = pane.view().buffer_id;
        let app = pane.harness.state_mut();
        app.set_buffer_markdown(id, false);
        pane.harness.run_steps(3);
        if edited {
            pane.point_at(pane.rect().center());
            pane.button(pane.rect().center(), true);
            pane.button(pane.rect().center(), false);
            pane.frame(egui::Event::Text("\nx\n".into()));
        }
        let app = pane.harness.state_mut();
        app.set_buffer_markdown(id, true);
        wait_for_fences(&mut pane);
        let app = pane.harness.state_mut();
        let line = 0;
        let fences = app.state.background_io.markdown_fences.get_mut(id).unwrap();
        assert!(
            fences
                .views()
                .get(line)
                .is_some_and(|view| view.wrap() == Some(true)),
            "{edited}"
        );
    }
}

/// The frame a jump lands in has the numbers of the lines it shows, not
/// those of the lines it left.
#[test]
fn a_jump_shows_the_numbers_of_the_lines_it_lands_on() {
    let mut pane = Pane::new(&lines(1000, "line"), true);
    let at = pane.rect().center();
    pane.button(at, true);
    pane.button(at, false);
    pane.key(egui::Key::End, egui::Modifiers::COMMAND);
    pane.harness.run_steps(4);
    let far = numbers(&pane);
    assert!(far.iter().all(|(number, _)| *number > 900), "{far:?}");
    pane.key(egui::Key::Home, egui::Modifiers::COMMAND);
    let landed = numbers(&pane);
    let top: Vec<usize> = landed.iter().map(|(number, _)| *number).take(3).collect();
    assert_eq!(top, [1, 2, 3], "{landed:?}");
}

/// The chars of the row at the top of the view.
fn top_row(pane: &Pane) -> std::ops::Range<u32> {
    let tab = pane.harness.state().tab_manager.active_tab().unwrap();
    let view = pane.view();
    let offset = view.editor_pixel_offset_resolved(tab.active_buffer()).y;
    let snapshot = view.latest_display_snapshot.as_ref().unwrap();
    let row = snapshot.row_for_document_row(offset / snapshot.row_height() + 0.01);
    snapshot.row_char_range(row.unwrap()).unwrap()
}

/// How far the rows that are in both moved, at most.
fn moved(
    before: &std::collections::HashMap<String, f32>,
    after: &std::collections::HashMap<String, f32>,
) -> f32 {
    let distances = before
        .iter()
        .filter_map(|(row, y)| Some((after.get(row)? - y).abs()));
    distances
        .max_by(f32::total_cmp)
        .expect("some rows are in both")
}

/// Long lines, tables with tall lines, and both.
fn texts_to_zoom() -> [(&'static str, String); 4] {
    let words = |name: &str, count: usize| -> String { words(name, 3 * count) };
    let long = |name: &str| -> String {
        let line = |line: usize| match line % 10 {
            0 => words(&format!("{name}{line}w"), 20) + "\n",
            _ => format!("{name} {line}\n"),
        };
        (0..40).map(line).collect()
    };
    let paragraph = |name: &str, index: usize| {
        let words = words(&format!("{name}{index}w"), 5 + index * 7 % 40);
        format!("{words}\n\n")
    };
    let tables = [
        long("one"),
        table("t", 60),
        long("two"),
        table("u", 60),
        long("three"),
    ];
    let both = (0..12).map(|index| {
        let above = paragraph("p", index) + &paragraph("q", index + 3);
        format!("{above}{}\n", table(&format!("t{index}w"), 60))
    });
    [
        ("tables", tables.join("\n")),
        ("some long lines", long("a") + &long("b") + &long("c")),
        (
            "paragraphs",
            (0..200).map(|index| paragraph("p", index)).collect(),
        ),
        ("tables and paragraphs", both.collect()),
    ]
}

/// Zooms `pane` and checks that the text at the top stays there, that the
/// frames after it show nothing else, and that one layout does.
fn zoom_in_place(pane: &mut Pane, by: f32, top: u32, case: &str) {
    let passes = |pane: &Pane| pane.harness.ctx.cumulative_pass_nr();
    let before = passes(pane);
    pane.frame(egui::Event::Zoom(by));
    let case = format!("{case}, {}", pane.view().zoom_factor());
    assert_eq!(passes(pane) - before, 1, "{case}: passes");
    let shown = rows(pane);
    assert!(
        top_row(pane).contains(&top),
        "{case}: {top} {:?}",
        top_row(pane)
    );
    for frame in 0..5 {
        pane.harness.run_steps(1);
        let by = moved(&shown, &rows(pane));
        assert!(by < 0.1, "{case}, frame {frame}: moved {by}");
    }
}

/// Zooming, the text at the top of the view stays there, in every frame; back
/// at 100 % the view is where it was.
#[test]
fn zooming_keeps_the_text_at_the_top() {
    for (name, text) in texts_to_zoom() {
        for scrolled in [0.0, 500.0, 1100.0, 1700.0] {
            let mut pane = Pane::new(&text, false);
            if name.contains("tables") {
                wait_for_fences(&mut pane);
            }
            pane.point_at(pane.rect().center());
            pane.wheel(-scrolled);
            pane.harness.run_steps(20);
            let (top, before) = (top_row(&pane).start, rows(&pane));
            let case = format!("{name}, {scrolled}");
            for by in [1.1, 1.1, 1.1, 1.1, 1.0 / 1.1, 0.8, 1.3, 1.02, 0.9] {
                zoom_in_place(&mut pane, by, top, &case);
            }
            zoom::active_view(pane.harness.state_mut(), zoom::ZoomChange::Reset);
            pane.harness.run_steps(1);
            let by = moved(&before, &rows(&pane));
            assert!(by < 0.1, "{case}: {by} from where it was");
        }
    }
}

/// Also deep in a paragraph of more rows than are laid out above a low view,
/// by steps large and small.
#[test]
fn zooming_in_a_low_view_keeps_the_text_at_the_top() {
    let [.., (_, paragraphs), _] = texts_to_zoom();
    for scrolled in [300.0, 700.0, 1500.0, 2300.0] {
        let mut pane = Pane::new(&paragraphs, false);
        pane.harness.set_size(egui::vec2(500.0, 420.0));
        pane.harness.run_steps(5);
        pane.point_at(pane.rect().center());
        pane.wheel(-scrolled);
        pane.harness.run_steps(20);
        let top = top_row(&pane).start;
        for by in [2.0, 1.1, 1.1, 1.1, 0.25, 0.5, 4.0, 1.7, 0.4] {
            zoom_in_place(&mut pane, by, top, &format!("{scrolled}"));
        }
    }
}

/// At the end of the text zooming out brings lines from above into view, in
/// the same frame.
#[test]
fn zooming_out_at_the_end_shows_no_more_than_the_blank_rows() {
    for (name, text) in texts_to_zoom() {
        let mut pane = Pane::new(&text, false);
        if name.contains("tables") {
            wait_for_fences(&mut pane);
        }
        zoom::active_view(pane.harness.state_mut(), zoom::ZoomChange::Factor(2.0));
        pane.harness.run_steps(3);
        pane.point_at(pane.rect().center());
        pane.wheel(-1.0e6);
        pane.harness.run_steps(30);
        for by in [0.9, 0.9, 0.5] {
            pane.frame(egui::Event::Zoom(by));
            let shown = rows(&pane);
            for frame in 0..5 {
                pane.harness.run_steps(1);
                let by = moved(&shown, &rows(&pane));
                assert!(by < 0.1, "{name}, frame {frame}: moved {by}");
            }
        }
    }
}

/// Zoomed deep in a very long first line, the view still goes to its start.
#[test]
fn the_start_of_a_long_first_line_can_be_scrolled_to() {
    let mut text: String = words("first", 900);
    text.push_str(&"\nmore".repeat(200));
    let mut pane = Pane::new(&text, false);
    pane.point_at(pane.rect().center());
    pane.wheel(-300.0);
    pane.harness.run_steps(20);
    let top = top_row(&pane).start;
    for by in [2.0, 1.1, 1.1] {
        zoom_in_place(&mut pane, by, top, "first line");
    }
    for _ in 0..100 {
        pane.wheel(200.0);
        pane.harness.run_steps(3);
    }
    pane.harness.run_steps(20);
    assert_eq!(top_row(&pane).start, 0);
}
