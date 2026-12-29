//! Tables wrapped to the pane and columns of a set width: the galley still
//! holds the text as written, every cell keeps to its column, and the caret,
//! the pointer, the selection and the arrow keys work by what is on screen.
use super::support::{
    Ed, Frame, cells, char_index, grid, grid_in, key_event, line_start, metrics_guard,
    proportional_grid, scales_and_directions, selection_rects,
};
use crate::app::domain::TableGeometry;
use eframe::egui::{self, Key, Modifiers};

/// A table with short cells, long ones, padding, an escaped pipe, a word
/// wider than any column, an empty cell and one line on its own row.
const TEXT: &str = concat!(
    "Before\n\n",
    "| Name | What it is for, at some length, so that it wraps | Notes |\n",
    "|:-----|------------------------------------------:|---|\n",
    "| a | short | x |\n",
    "| second row | The quick brown fox jumps over the lazy dog and then it goes on to jump over a \\| pipe as well, twice over, until the line is long | A word_that_is_much_longer_than_any_column_could_be_in_this_pane_so_it_breaks_in_the_middle and more |\n",
    "|   padded      |                                                                                                            | また日本語の長い文章がここに入りますので折り返しが必要になりますよね |\n",
    "| last | one | two |\n",
    "\nAfter the table, a line of text.\n",
);
const HEADER: usize = 2;

fn wrap(ed: &Ed, line: usize, wrap: bool) {
    let mut fences = ed.fences.as_ref().unwrap().borrow_mut();
    fences.views_mut().set_wrap(line, wrap);
}

fn set_width(ed: &Ed, line: usize, columns: usize, column: usize, share: f32) {
    let mut fences = ed.fences.as_ref().unwrap().borrow_mut();
    fences
        .views_mut()
        .set_widths(line, columns, [(column, Some(share))]);
}

fn width_of(ed: &Ed, line: usize, columns: usize, column: usize) -> Option<f32> {
    let fences = ed.fences.as_ref().unwrap().borrow();
    let view = fences.views().get(line)?;
    view.widths(columns).get(column).copied().flatten()
}

fn wrapped_grid(scale: f32, right_to_left: bool) -> (Ed, Frame) {
    // Wider than the pane: under right-to-left order no grid until wrapped.
    let mut ed = Ed::new(TEXT, true).with_proportional_font(18.0);
    ed.right_to_left = right_to_left;
    ed.ctx.set_pixels_per_point(scale);
    ed.settle();
    wrap(&ed, HEADER, true);
    let frame = ed.settle();
    assert!(ed.parts().is_some(), "a grid");
    (ed, frame)
}

fn table(ed: &Ed) -> TableGeometry {
    ed.parts().unwrap().tables[0].clone()
}

fn galley_text(galley: &egui::Galley) -> String {
    let mut text = String::new();
    for row in &galley.rows {
        text.extend(row.glyphs.iter().map(|glyph| glyph.chr));
        if row.ends_with_newline {
            text.push('\n');
        }
    }
    text
}

/// The galley-local rectangle of each cell of `table`, from pipe to pipe.
fn cell_area(
    table: &TableGeometry,
    galley: &egui::Galley,
    row: usize,
    column: usize,
) -> egui::Rect {
    let left = galley.rows[table.galley_row].pos.x;
    let pipe = |pipe| left + table.line_x(pipe).unwrap();
    egui::Rect::from_x_y_ranges(
        pipe(column)..=pipe(column + 1),
        table.y_range(galley, row).unwrap(),
    )
}

/// Where the glyphs of a cell are, but for blanks: where a row wraps they
/// hang over.
fn cell_glyphs(
    table: &TableGeometry,
    galley: &egui::Galley,
    row: usize,
    column: usize,
) -> Vec<egui::Rect> {
    let cell = table.cell(row, column).unwrap();
    let mut rects = Vec::new();
    for (galley_row, chars) in super::super::layout::line_pieces(table, galley, row) {
        let placed = &galley.rows[galley_row];
        let in_cell = chars.start.max(cell.start)..chars.end.min(cell.end);
        let glyphs = in_cell.map(|index| &placed.glyphs[index - chars.start]);
        rects.extend(glyphs.filter(|glyph| glyph.chr != ' ').map(|glyph| {
            let left = placed.pos.x + glyph.pos.x;
            let x = left..=left + glyph.advance_width;
            egui::Rect::from_x_y_ranges(x, placed.rect().y_range())
        }));
    }
    rects
}

#[test]
fn a_wrapped_table_fits_the_pane_and_holds_the_text_as_written() {
    let _metrics = metrics_guard();
    for (scale, right_to_left) in scales_and_directions() {
        let case = format!("{scale} {right_to_left}");
        let (ed, frame) = wrapped_grid(scale, right_to_left);
        assert_eq!(galley_text(&frame.galley), TEXT, "{case}");
        let table = table(&ed);
        assert!(table.width() <= ed.viewport.x, "{case}: {}", table.width());
        let tall = &ed.parts().unwrap().tall_lines;
        let lines: Vec<usize> = tall.iter().map(|tall| tall.scroll_row).collect();
        assert_eq!(lines, [HEADER, 5, 6], "{case}");
        // Every line of the text is below the one before it.
        let mut bottom = frame.galley.rows[1].rect().max.y;
        for row in 0..table.row_count() {
            let y = table.y_range(&frame.galley, row).unwrap();
            assert!((y.min - bottom).abs() < 0.9, "{case}: row {row}");
            bottom = y.max;
        }
        let after = frame.galley.rows.iter().rev().nth(2).unwrap();
        assert!((after.min_y() - bottom).abs() < 0.9, "{case}");
        for row in (0..table.row_count()).filter(|row| table.hidden_row() != Some(*row)) {
            for column in 0..table.columns {
                let area = cell_area(&table, &frame.galley, row, column).expand(0.6);
                for glyph in cell_glyphs(&table, &frame.galley, row, column) {
                    assert!(area.contains_rect(glyph), "{case}: {glyph} {area}");
                }
            }
        }
        assert_eq!(ed.text(), TEXT);
        assert_eq!(ed.undo_depth(), Ed::new(TEXT, true).undo_depth(), "{case}");
        assert!(!ed.buffer.is_dirty);
    }
}

/// A table the user left alone wraps with word wrap, as long as its columns
/// stay readable.
#[test]
fn word_wrap_wraps_tables() {
    let _metrics = metrics_guard();
    for (scale, right_to_left) in scales_and_directions() {
        let mut ed = Ed::new(TEXT, true).with_proportional_font(18.0);
        ed.right_to_left = right_to_left;
        ed.ctx.set_pixels_per_point(scale);
        let by_word_wrap = ed.settle();
        assert!(table(&ed).wraps && table(&ed).width() <= ed.viewport.x);
        wrap(&ed, HEADER, true);
        assert_eq!(*ed.settle().galley, *by_word_wrap.galley, "{scale}");
    }
    let row = |cell: &str| format!("|{}\n", format!(" {cell} |").repeat(40));
    let many = row("a few words") + &row("---") + &row("some more words");
    let mut ed = Ed::new(&many, true).with_proportional_font(18.0);
    ed.settle();
    assert!(!table(&ed).wraps && table(&ed).width() > ed.viewport.x);
    wrap(&ed, 0, true);
    ed.settle();
    assert!(table(&ed).wraps);
}

/// A table keeps its width in the window at every zoom, whether it fills the
/// pane at 100 % or not, and holds the text as written.
#[test]
fn zooming_keeps_a_table_where_it_is() {
    let _metrics = metrics_guard();
    let small = "Before\n\n| Name | Of what | Since |\n|---|---|---|\n| Ann \u{1F600} | two apples or so, and a pear | 2020 |\n";
    for (text, scale, right_to_left) in [
        (TEXT, 1.0, false),
        (TEXT, 1.25, true),
        (small, 1.0, false),
        (small, 1.75, true),
    ] {
        let mut ed = Ed::new(text, true).with_proportional_font(18.0);
        ed.right_to_left = right_to_left;
        ed.ctx.set_pixels_per_point(scale);
        ed.settle();
        let whole = table(&ed);
        assert!(whole.wraps && whole.width() <= ed.viewport.x);
        let steps = (5..=30).chain([40, 60, 80]).rev().chain([10]);
        for zoom in steps.map(|tenths: u8| f32::from(tenths) / 20.0) {
            ed.zoom_to(zoom);
            let frame = ed.settle();
            let case = format!("{scale} {right_to_left} {zoom}");
            let table = table(&ed);
            let same = (table.width() - whole.width()).abs() <= 1.0 / scale + 0.01;
            // Its words need the room.
            let grown = zoom > 1.5 && (whole.width()..=ed.viewport.x).contains(&table.width());
            assert!(same || grown, "{case}: {} {}", table.width(), whole.width());
            // The outer lines stay on the same pixels.
            for pipe in [0, table.columns] {
                let moved = table.line_x(pipe).unwrap() - whole.line_x(pipe).unwrap();
                assert!(
                    moved.abs() < 0.01 || pipe > 0 && grown,
                    "{case}: {pipe} by {moved}"
                );
            }
            assert_eq!(galley_text(&frame.galley), text, "{case}");
        }
        ed.zoom_to(1.0);
        ed.settle();
        let pixel = |x: &f32| (x * 8.0).round();
        let back: Vec<f32> = table(&ed).pipe_x.iter().map(pixel).collect();
        assert_eq!(back, whole.pipe_x.iter().map(pixel).collect::<Vec<_>>());
    }
}

/// What a large table's characters take at one size only is not kept for
/// another: zoomed and back, its columns are as wide as they were.
#[test]
fn a_large_table_with_emoji_is_as_wide_when_zoomed_back() {
    let _metrics = metrics_guard();
    let row = "| \u{2764}\u{FE0F} \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} text | x |\n";
    let text = format!("| A | B |\n|---|---|\n{}", row.repeat(3000));
    let mut ed = Ed::new(&text, true).with_proportional_font(18.0);
    ed.word_wrap = false;
    ed.settle();
    let whole = table(&ed).width();
    for zoom in [0.4, 1.0, 1.35, 1.0, 3.7, 1.0] {
        ed.zoom_to(zoom);
        ed.settle();
        let width = table(&ed).width();
        assert!(zoom != 1.0 || width == whole, "{width} {whole}");
    }
}

/// Unwrapped again, and with widths reset, a table is laid out as it was.
#[test]
fn a_table_is_as_it_was_when_nothing_is_set() {
    let _metrics = metrics_guard();
    let (mut ed, _) = proportional_grid(TEXT, 1.25, false);
    ed.word_wrap = false;
    let before = ed.settle();
    wrap(&ed, HEADER, true);
    set_width(&ed, HEADER, 3, 1, 0.15);
    assert!(!ed.settle().galley.rows.len().eq(&before.galley.rows.len()));
    wrap(&ed, HEADER, false);
    ed.fences
        .as_ref()
        .unwrap()
        .borrow_mut()
        .views_mut()
        .reset_widths(HEADER);
    let after = ed.settle();
    assert_eq!(*after.galley, *before.galley);
    // A width that narrows nothing keeps every line one row.
    set_width(&ed, HEADER, 3, 0, 0.8);
    let wider = ed.settle();
    assert_eq!(wider.galley.rows.len(), before.galley.rows.len());
    let step = |table: &TableGeometry| table.pipe_x[1] - table.pipe_x[0];
    assert!((step(&table(&ed)) - 0.8 * ed.viewport.x).abs() < 1.0);
}

/// Where a caret is drawn, a click puts it back; the caret of every position
/// is in its cell.
#[test]
fn a_click_on_a_caret_keeps_it() {
    let _metrics = metrics_guard();
    for (scale, right_to_left) in [(1.0, false), (1.25, true), (2.0, false)] {
        let (mut ed, frame) = wrapped_grid(scale, right_to_left);
        let table = table(&ed);
        for row in (0..table.row_count()).filter(|row| table.hidden_row() != Some(*row)) {
            for column in 0..table.columns {
                let area = cell_area(&table, &frame.galley, row, column).expand(8.0);
                for index in table.cell(row, column).unwrap().step_by(7) {
                    let caret = super::support::caret_rect(&mut ed, index);
                    let center = caret.center() - frame.origin.to_vec2();
                    let case = format!("{scale} {right_to_left} {index}: {center} in {area}");
                    assert!(area.contains(center), "{case}");
                    assert!(caret.height() < 40.0, "{case}");
                    ed.click(caret.center());
                    let clicked = ed.cursor();
                    let again = super::support::caret_rect(&mut ed, clicked);
                    assert!(
                        (again.center() - caret.center()).length() < 1.5,
                        "{case} {again} {caret} {clicked}"
                    );
                    ed.click(egui::pos2(caret.center().x, frame.origin.y - 900.0));
                }
            }
        }
    }
}

/// A selection covers the chars it holds and nothing beside them.
#[test]
fn a_selection_covers_its_own_cells() {
    let _metrics = metrics_guard();
    let (mut ed, frame) = wrapped_grid(1.0, false);
    let table = table(&ed);
    let row = 3;
    let area =
        |column| cell_area(&table, &frame.galley, row, column).translate(frame.origin.to_vec2());
    let cell = cells(TEXT, HEADER + row)[1].clone();
    // Inside one cell: one rectangle for each of its rows, all in the cell.
    ed.select(cell.start + 5, cell.end - 5);
    let rects = selection_rects(&ed.settle());
    assert!(rects.len() > 2, "{rects:?}");
    for rect in &rects {
        assert!(
            area(1).expand(0.5).contains_rect(*rect),
            "{rect} {}",
            area(1)
        );
    }
    // From one cell to the next but one: the cell between is covered whole.
    ed.select(
        cells(TEXT, HEADER + row)[0].start + 2,
        cells(TEXT, HEADER + row)[2].start + 6,
    );
    let rects = selection_rects(&ed.settle());
    assert!(rects.contains(&area(1)), "{rects:?} {}", area(1));
    // Across the lines: whole, out to the editor's edge.
    ed.select(0, TEXT.chars().count());
    let rects = selection_rects(&ed.settle());
    let whole = rects
        .iter()
        .find(|rect| rect.y_range() == area(0).y_range());
    assert!(whole.unwrap().max.x >= ed.viewport.x, "{rects:?}");
    // Copying gives the text as written.
    let frame = ed.frame(vec![egui::Event::Copy]);
    let copied = frame.output.platform_output.commands;
    assert!(
        copied.iter().any(|command| {
            matches!(command, egui::OutputCommand::CopyText(text) if text == TEXT)
        })
    );
}

/// Down goes through the rows of a cell, then to the row below in the same
/// column, and Up back the same way.
#[test]
fn up_and_down_go_through_the_rows_of_a_cell() {
    let _metrics = metrics_guard();
    for right_to_left in [false, true] {
        let (mut ed, frame) = wrapped_grid(1.0, right_to_left);
        let table = table(&ed);
        let first = cells(TEXT, HEADER + 2)[1].start + 3;
        let caret = super::support::caret_rect(&mut ed, first);
        ed.click(caret.center());
        let mut seen = vec![ed.cursor()];
        let mut ys = Vec::new();
        for _ in 0..30 {
            ed.press(&[Key::ArrowDown]);
            seen.push(ed.cursor());
            let Some((row, column)) = table.cell_of_char(ed.cursor()) else {
                break;
            };
            assert_eq!(column, 1, "{seen:?}");
            ed.view.clear_ime_output();
            let caret = ed.frame(Vec::new()).output.platform_output.ime.unwrap();
            ys.push(caret.cursor_rect.center().y);
            assert!(row >= 2, "{seen:?}");
        }
        assert!(
            table.cell_of_char(ed.cursor()).is_none(),
            "out below: {seen:?}"
        );
        assert!(ys.windows(2).all(|y| y[0] < y[1]), "{ys:?}");
        let rows = |row| {
            let y = table.y_range(&frame.galley, row).unwrap();
            (y.span() / 24.0).round() as usize
        };
        assert!(ys.len() >= rows(3).min(4) + 2, "{ys:?}");
        // Back up from the last row.
        ed.press(&[Key::ArrowUp]);
        let mut back = vec![ed.cursor()];
        while table
            .cell_of_char(ed.cursor())
            .is_some_and(|(row, _)| row > 2)
        {
            ed.press(&[Key::ArrowUp]);
            back.push(ed.cursor());
            assert!(back.len() < 30, "{back:?}");
        }
        let row = table.cell_of_char(ed.cursor()).map(|(row, _)| row);
        assert_eq!(row, Some(2), "{back:?}");
    }
}

/// Shift with the arrows, and the page keys, go on through tall lines.
#[test]
fn plain_movement_passes_tall_lines() {
    let _metrics = metrics_guard();
    let (mut ed, _) = wrapped_grid(1.0, false);
    let end = TEXT.chars().count();
    ed.caret_at(3);
    let mut last = 3;
    for _ in 0..40 {
        ed.press_with(Key::ArrowDown, Modifiers::SHIFT);
        if ed.cursor() == last {
            break;
        }
        assert!(
            ed.cursor() > last || ed.cursor() + 60 > last,
            "{last} {}",
            ed.cursor()
        );
        last = ed.cursor();
    }
    assert!(last >= line_start(TEXT, 8), "{last}");
    assert_eq!(ed.selection().start, 3);
    for _ in 0..40 {
        ed.press_with(Key::ArrowUp, Modifiers::SHIFT);
    }
    assert!(ed.cursor() <= 6, "{}", ed.cursor());
    ed.press(&[Key::PageDown]);
    assert!(ed.cursor() >= line_start(TEXT, 8) && ed.cursor() <= end);
    ed.press(&[Key::PageUp]);
    assert!(ed.cursor() <= 6, "{}", ed.cursor());
}

/// Typing in a wrapped cell lays it out again; the table stays wrapped when
/// lines above it come and go.
#[test]
fn edits_keep_a_table_as_it_is_shown() {
    let _metrics = metrics_guard();
    let mut ed = grid(TEXT);
    wrap(&ed, HEADER, true);
    set_width(&ed, HEADER, 3, 0, 0.125);
    ed.settle();
    let at = char_index(TEXT, "brown");
    ed.caret_at(at);
    ed.type_text("very ");
    assert!(ed.parts().unwrap().has_tall_lines());
    ed.caret_at(0);
    ed.type_text("One\nmore ");
    ed.settle();
    assert_eq!(ed.text().lines().nth(1), Some("more Before"));
    assert_eq!(width_of(&ed, HEADER + 1, 3, 0), Some(0.125));
    assert!(ed.parts().unwrap().has_tall_lines());
    ed.press_with(Key::Z, Modifiers::COMMAND);
    ed.press_with(Key::Z, Modifiers::COMMAND);
    ed.settle();
    assert_eq!(ed.text(), TEXT);
    assert_eq!(width_of(&ed, HEADER, 3, 0), Some(0.125));
}

fn pointer(pos: egui::Pos2, pressed: Option<bool>) -> Vec<egui::Event> {
    let mut events = vec![egui::Event::PointerMoved(pos)];
    events.extend(pressed.map(|pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }));
    events
}

/// The screen position of the line that resizes `column`.
fn column_line(ed: &Ed, frame: &Frame, column: usize) -> egui::Pos2 {
    let table = table(ed);
    let left = frame.galley.rows[table.galley_row].pos.x;
    let ends_with_text = left > frame.galley.rect.left() + 1.0;
    let pipe = if ends_with_text { column } else { column + 1 };
    let y = table.y_range(&frame.galley, 2).unwrap().center();
    frame.origin + egui::vec2(left + table.line_x(pipe).unwrap(), y)
}

/// Tables whose column lines are dragged, in either reading order and wrapped
/// or not, with the caret above them.
fn draggable_grids() -> impl Iterator<Item = (String, Ed, Frame)> {
    let cases = [(false, false), (false, true), (true, true)].into_iter();
    cases.map(|(right_to_left, wraps)| {
        let (mut ed, _) = wrapped_grid(1.0, right_to_left);
        wrap(&ed, HEADER, wraps);
        ed.caret_at(2);
        let frame = ed.settle();
        (format!("{right_to_left} {wraps}"), ed, frame)
    })
}

#[test]
fn dragging_a_column_line_sets_its_width() {
    let _metrics = metrics_guard();
    for (case, mut ed, frame) in draggable_grids() {
        let line = column_line(&ed, &frame, 1);
        let hover = ed.send(pointer(line, None));
        let icon = hover.output.platform_output.cursor_icon;
        assert_eq!(icon, egui::CursorIcon::ResizeColumn, "{case}");
        let _ = ed.frame(pointer(line, Some(true)));
        for by in [10.0, 30.0, 60.0] {
            let at = line + egui::vec2(-by, 40.0);
            let frame = ed.frame(pointer(at, None));
            // In the same frame, the line is where the pointer is.
            let now = column_line(&ed, &frame, 1).x;
            assert!((now - at.x).abs() <= 1.0, "{case}: {now} {}", at.x);
        }
        // Moved and released in one frame: that counts, too.
        let at = line + egui::vec2(-75.0, 0.0);
        let _ = ed.frame(pointer(at, Some(false)));
        let frame = ed.settle();
        let now = column_line(&ed, &frame, 1).x;
        assert!((now - at.x).abs() <= 1.0, "{case}: {now} {}", at.x);
        assert_eq!(ed.cursor(), 2, "{case}: the caret stays");
        assert!(width_of(&ed, HEADER, 3, 1).is_some(), "{case}");
        assert_eq!(ed.text(), TEXT);
        assert_eq!(ed.undo_depth(), Ed::new(TEXT, true).undo_depth());
    }
}

#[test]
fn a_column_keeps_one_character_and_gets_its_width_back() {
    let _metrics = metrics_guard();
    for (case, mut ed, frame) in draggable_grids() {
        let line = column_line(&ed, &frame, 1);
        let _ = ed.frame(pointer(line, Some(true)));
        let _ = ed.frame(pointer(line - egui::vec2(75.0, 0.0), Some(false)));
        // Down to one character and no farther.
        let frame = ed.settle();
        let line = column_line(&ed, &frame, 1);
        let _ = ed.frame(pointer(line, Some(true)));
        let _ = ed.frame(pointer(line - egui::vec2(3000.0, 0.0), None));
        let _ = ed.send(pointer(line, None));
        let _ = ed.frame(pointer(line - egui::vec2(3000.0, 0.0), None));
        let frame = ed.settle();
        let table = table(&ed);
        let width = table.pipe_x[2] - table.pipe_x[1] - table.pipe_width;
        assert!((18.0..=22.0).contains(&width), "{case}: {width}");
        assert_eq!(galley_text(&frame.galley), TEXT, "{case}");
        // Escape puts it back, and the button still held selects nothing.
        let _ = ed.frame(vec![key_event(Key::Escape, Modifiers::NONE)]);
        let _ = ed.frame(pointer(line + egui::vec2(50.0, 60.0), None));
        let frame = ed.settle();
        let back = column_line(&ed, &frame, 1);
        assert!((back.x - line.x).abs() <= 1.0, "{case}: {back} {line}");
        let _ = ed.send(pointer(line, Some(false)));
        assert_eq!(ed.selection(), 2..2, "{case}");
        // A double-click makes it automatic.
        for pressed in [true, false, true, false] {
            let _ = ed.frame(pointer(back, Some(pressed)));
        }
        ed.settle();
        assert_eq!(width_of(&ed, HEADER, 3, 1), None, "{case}");
        assert_eq!(ed.cursor(), 2, "{case}");
    }
}

/// Every column a character wide: each char is on a row of its own, and the
/// text is still all there.
#[test]
fn columns_of_one_character_work() {
    let _metrics = metrics_guard();
    let (mut ed, _) = wrapped_grid(1.0, false);
    for column in 0..3 {
        set_width(&ed, HEADER, 3, column, 0.0);
    }
    let frame = ed.settle();
    assert_eq!(galley_text(&frame.galley), TEXT);
    let table = table(&ed);
    for column in 0..3 {
        let width = table.pipe_x[column + 1] - table.pipe_x[column] - table.pipe_width;
        assert!((18.0..=22.0).contains(&width), "{width}");
    }
}

/// While scrolling through a line taller than the view, what is on screen
/// moves smoothly and the first line stays where its line puts it.
#[test]
fn a_tall_line_scrolls_by_its_own_height() {
    let _metrics = metrics_guard();
    let long = "word ".repeat(1500);
    let text = format!(
        "one\n\n| a | b |\n|---|---|\n| x | {long} |\n\nafter\n{}",
        "end\n".repeat(80)
    );
    let mut ed = Ed::new(&text, true);
    wrap(&ed, 2, true);
    let frame = ed.settle();
    let parts = ed.parts().unwrap();
    let tall = parts.tall_lines[0].clone();
    assert!(tall.extra > 2.0 * ed.viewport.y, "{}", tall.extra);
    let row_height = ed.snapshot().row_height();
    let shown = |frame: &Frame| frame.origin.y + frame.galley.rows[0].min_y();
    let mut y = shown(&frame);
    let mut top = 0.0;
    for _ in 0..200 {
        let to = parts.travel(top, 37.0, 0, row_height);
        top = to;
        ed.top_line = 0;
        ed.top_rows = to / row_height;
        let frame = ed.settle();
        let snapshot_line = ed
            .snapshot()
            .logical_line_for(crate::app::ui::scrolling::DisplayRow(0));
        if snapshot_line != Some(0) {
            break;
        }
        let now = shown(&frame) - to;
        assert!((y - now - 37.0).abs() < 1.6, "{top}: {y} to {now}");
        y = now;
    }
    assert!(top > row_height * 5.0, "{top}");
}

/// Right to left, a table beside wider text ends where that does: its lines
/// are dragged from the other side, and still follow the pointer.
#[test]
fn a_table_that_ends_with_the_text_is_resized_from_the_left() {
    let _metrics = metrics_guard();
    let text = format!(
        "{}\n\n| ab | cd |\n|---|---|\n| some words | x |\n",
        "a long line of text ".repeat(20)
    );
    for wraps in [false, true] {
        let mut ed = grid_in(&text, true);
        wrap(&ed, 2, wraps);
        let frame = ed.settle();
        let right = |ed: &Ed, frame: &Frame| {
            let table = table(ed);
            let left = frame.origin.x + frame.galley.rows[table.galley_row].pos.x;
            left + table.line_x(table.columns).unwrap()
        };
        let edge = right(&ed, &frame);
        let line = column_line(&ed, &frame, 0);
        let _ = ed.send(pointer(line, None));
        let _ = ed.frame(pointer(line, Some(true)));
        for by in [-20.0, -45.0, 25.0] {
            let at = line + egui::vec2(by, 0.0);
            let frame = ed.frame(pointer(at, None));
            let now = column_line(&ed, &frame, 0).x;
            assert!((now - at.x).abs() <= 1.5, "{wraps}: {now} {}", at.x);
            assert!((right(&ed, &frame) - edge).abs() <= 1.5, "{wraps}");
        }
        let _ = ed.send(pointer(line, Some(false)));
        assert_eq!(ed.text(), text);
    }
}

/// Wherever an edit moves a table's header, the table stays as it is shown,
/// and one that is deleted comes back so.
#[test]
fn a_table_is_followed_through_edits_at_its_header() {
    let _metrics = metrics_guard();
    let start = line_start(TEXT, HEADER);
    let end = line_start(TEXT, HEADER + 6);
    let shown = |ed: &Ed, line| width_of(ed, line, 3, 0) == Some(0.125);
    let mut ed = grid(TEXT);
    wrap(&ed, HEADER, true);
    set_width(&ed, HEADER, 3, 0, 0.125);
    ed.settle();
    let undo = |ed: &mut Ed| {
        ed.press_with(Key::Z, Modifiers::COMMAND);
        ed.settle();
        assert_eq!(ed.text(), TEXT);
    };
    // A line break right before it.
    ed.caret_at(start - 1);
    ed.press(&[Key::Enter]);
    ed.settle();
    assert!(shown(&ed, HEADER + 1));
    undo(&mut ed);
    assert!(shown(&ed, HEADER));
    // With the lines before it, and alone; pasted over; and almost all the text.
    for (from, to, with) in [
        (0, end, None),
        (start, end, None),
        (0, start + 5, Some("new\nlines\nhere")),
        (0, TEXT.chars().count() - 3, None),
    ] {
        ed.select(from, to);
        match with {
            Some(text) => {
                let _ = ed.send(vec![egui::Event::Paste(text.into())]);
            }
            None => ed.press(&[Key::Delete]),
        }
        ed.settle();
        assert_ne!(ed.text(), TEXT);
        undo(&mut ed);
        assert!(shown(&ed, HEADER), "{from}..{to}");
        assert!(ed.parts().unwrap().has_tall_lines(), "{from}..{to}");
    }
}

/// At the first and last line of a text, a wrapped one, extending a selection
/// up or down never goes sideways into the pieces beside the caret.
#[test]
fn extending_a_selection_stops_at_the_edges_of_the_text() {
    let _metrics = metrics_guard();
    let long = "words of a cell that wraps ".repeat(12);
    let text = format!("| {long}| {long}|\n|---|---|\n| {long}| {long}|");
    let mut ed = grid(&text);
    wrap(&ed, 0, true);
    ed.settle();
    assert_eq!(ed.parts().unwrap().tall_lines.len(), 2);
    for line in [0, 2] {
        let key = [Key::ArrowUp, Key::ArrowDown][line / 2];
        for cell in cells(&text, line) {
            let index = [cell.start + 3, cell.end - 3][line / 2];
            ed.caret_at(index);
            ed.press_with(key, Modifiers::SHIFT);
            assert_eq!(ed.cursor(), index, "line {line}");
        }
    }
}

const BLANKS: &str = "x\n\n| a |\tb\t|   c   |\n|---|---|---|\n|\t\tword\t\t| x y |     words and more     |\n| a\tb | \t |  |\n";

/// Tabs and lined-up padding in columns of one character: every char is in
/// its cell and right of the one before it, and so is a selection.
#[test]
fn blanks_stay_in_a_narrow_column() {
    let _metrics = metrics_guard();
    for scale in [1.0, 1.25, 1.5] {
        let mut ed = Ed::new(BLANKS, true).with_proportional_font(18.0);
        ed.ctx.set_pixels_per_point(scale);
        ed.settle();
        for column in 0..3 {
            set_width(&ed, 2, 3, column, 0.0);
        }
        let frame = ed.settle();
        assert_eq!(galley_text(&frame.galley), BLANKS);
        for (row, column) in [0, 2, 3]
            .into_iter()
            .flat_map(|row| (0..3).map(move |c| (row, c)))
        {
            chars_go_right(&ed, &frame, row, column);
            selection_stays_in(&mut ed, row, column);
        }
    }
}

fn chars_go_right(ed: &Ed, frame: &Frame, row: usize, column: usize) {
    let table = table(ed);
    let area = cell_area(&table, &frame.galley, row, column).expand(1.0);
    let cell = table.cell(row, column).unwrap();
    let mut last = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    for (galley_row, chars) in super::super::layout::line_pieces(&table, &frame.galley, row) {
        let placed = &frame.galley.rows[galley_row];
        for index in chars.start.max(cell.start)..chars.end.min(cell.end) {
            let x = placed.pos.x + placed.glyphs[index - chars.start].pos.x;
            assert!(area.x_range().contains(x), "{index} at {x}, {area}");
            let now = (placed.min_y(), x + 0.6);
            assert!(now >= last, "{index}: {now:?} after {last:?}");
            last = (now.0, x);
        }
    }
}

fn selection_stays_in(ed: &mut Ed, row: usize, column: usize) {
    let cell = cells(BLANKS, 2 + row)[column].clone();
    if cell.is_empty() {
        return;
    }
    ed.select(cell.start, cell.end);
    let frame = ed.settle();
    let area = cell_area(&table(ed), &frame.galley, row, column);
    let area = area.translate(frame.origin.to_vec2()).expand(1.0);
    let rects = selection_rects(&frame);
    assert!(
        rects.iter().all(|rect| area.contains_rect(*rect)),
        "{row} {column}"
    );
}

/// The column Down keeps to is the caret's, wherever it is now.
#[test]
fn up_and_down_keep_to_a_column_that_moved() {
    let _metrics = metrics_guard();
    let (mut ed, _) = wrapped_grid(1.0, false);
    let cell = cells(TEXT, 5)[1].clone();
    ed.caret_at(cell.start + 3);
    ed.press(&[Key::ArrowDown]);
    set_width(&ed, HEADER, 3, 0, 14.0);
    ed.settle();
    for key in [Key::ArrowDown, Key::ArrowUp, Key::ArrowUp] {
        ed.press(&[key]);
        let at = ed.cursor();
        assert!(cell.start <= at && at <= cell.end, "{key:?}: {at} {cell:?}");
    }
}

/// Going sideways over the end of a row, the caret is at the start of the
/// next one, both ways.
#[test]
fn left_and_right_pass_the_start_of_each_row() {
    let _metrics = metrics_guard();
    let (mut ed, _) = wrapped_grid(1.0, false);
    let cell = cells(TEXT, 5)[1].clone();
    ed.caret_at(cell.start + 1);
    let galley = ed.settle().galley;
    let table = table(&ed);
    let starts: Vec<usize> = super::super::layout::line_pieces(&table, &galley, 3)
        .map(|(_, chars)| chars.start)
        .filter(|start| cell.start + 2 < *start && *start < cell.end - 2)
        .collect();
    assert!(starts.len() > 1);
    for start in starts {
        let row = super::support::caret_rect(&mut ed, start + 1).min.y;
        for (from, key) in [(start - 1, Key::ArrowRight), (start + 1, Key::ArrowLeft)] {
            ed.caret_at(from);
            ed.press(&[key]);
            assert_eq!(ed.cursor(), start);
            let shown = ed.view.cursor_range.unwrap().primary;
            assert!(shown.prefer_next_row, "{key:?}");
            ed.press(&[Key::ArrowDown, Key::ArrowUp]);
            assert!(ed.cursor() >= start, "{key:?}: it was on the row at {row}");
        }
    }
}

const TWO: &str =
    "top\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n| c | d |\n|---|---|\n| 3 | 4 |\n\nend\n";

/// Two tables deleted together come back each as it was, and one inserted
/// before another does not take what that is shown with.
#[test]
fn tables_keep_their_own_widths_through_edits_of_several() {
    let _metrics = metrics_guard();
    let undo = |ed: &mut Ed| {
        ed.press_with(Key::Z, Modifiers::COMMAND);
        ed.settle();
    };
    let shown = |ed: &Ed, line| width_of(ed, line, 2, 0);
    for (from, to) in [(5, 60), (4, 58), (0, 57), (2, 45)] {
        let mut ed = grid(TWO);
        set_width(&ed, 2, 2, 0, 5.0);
        set_width(&ed, 6, 2, 0, 9.0);
        ed.select(from, to);
        ed.press(&[Key::Delete]);
        ed.settle();
        assert_eq!(shown(&ed, 2), None, "{from}..{to}: nothing is left of it");
        undo(&mut ed);
        assert_eq!(ed.text(), TWO);
        assert_eq!(shown(&ed, 2), Some(5.0), "{from}..{to}");
        assert_eq!(shown(&ed, 6), Some(9.0), "{from}..{to}");
    }
    let mut ed = grid(TWO);
    set_width(&ed, 6, 2, 0, 9.0);
    ed.caret_at(line_start(TWO, 5));
    let _ = ed.send(vec![egui::Event::Paste(
        "\n| new | one |\n|---|---|\n| 5 | 6 |\n\n".into(),
    )]);
    ed.settle();
    assert_eq!(
        ed.text().lines().nth(11),
        Some("| c | d |"),
        "{}",
        ed.text()
    );
    assert_eq!((shown(&ed, 6), shown(&ed, 11)), (None, Some(9.0)));
    // Right before its header.
    undo(&mut ed);
    ed.caret_at(line_start(TWO, 5));
    let _ = ed.send(vec![egui::Event::Paste("\n| n | o |\n|---|---|\n".into())]);
    ed.settle();
    assert_eq!(shown(&ed, 6), None);
}

/// Widths go with their columns, also when only one of them is set, and are
/// back after each undo.
#[test]
fn widths_go_with_their_columns() {
    use crate::app::domain::markdown::TableViews;
    let mut views = TableViews::at(9);
    views.set_widths(3, 3, [(1, Some(6.0))]);
    let widths = |views: &TableViews, columns| views.get(3).unwrap().widths(columns).to_vec();
    views.column_changed(3, 3, 1, false);
    assert_eq!(widths(&views, 2), [None, None]);
    views.column_changed(3, 2, 0, true);
    assert_eq!(widths(&views, 3), [None, None, None]);
    let mut views = TableViews::at(9);
    views.set_widths(3, 2, [(1, Some(6.0))]);
    views.column_changed(3, 2, 0, true);
    views.column_changed(3, 3, 3, true);
    assert_eq!(widths(&views, 4), [None, None, Some(6.0), None]);
    assert_eq!(widths(&views, 3), [None, None, Some(6.0)]);
    assert_eq!(widths(&views, 2), [None, Some(6.0)]);
}

/// Clusters of several chars, wide ones, and lines that end as Windows ends
/// them: nothing is lost, and a click finds the caret it was made on.
#[test]
fn clusters_and_line_endings_survive_wrapping() {
    let _metrics = metrics_guard();
    let words = "e\u{301}te\u{301} 👩‍👩‍👧 한국어 👍🏽 naïve ".repeat(9);
    let lf = format!("x\n\n| a | {words}|\n|---|---|\n| {words}| b |\n\nend\n");
    for text in [lf.clone(), lf.replace('\n', "\r\n")] {
        let mut ed = grid(&text);
        wrap(&ed, 2, true);
        set_width(&ed, 2, 2, 0, 6.0);
        let frame = ed.settle();
        // Which glyph of a cluster has which of its chars is egui's choice.
        let glyphs = galley_text(&frame.galley).chars().count();
        assert_eq!(glyphs, text.chars().count());
        let table = table(&ed);
        for row in [0, 2] {
            for cell in cells(&text, 2 + row) {
                for index in cell.step_by(5) {
                    let caret = super::support::caret_rect(&mut ed, index);
                    ed.click(caret.center());
                    let clicked = ed.cursor();
                    let again = super::support::caret_rect(&mut ed, clicked);
                    let apart = (again.center() - caret.center()).length();
                    assert!(apart < 1.5, "{index} {clicked}: {caret} {again}");
                    ed.click(egui::pos2(caret.center().x, frame.origin.y - 900.0));
                }
            }
        }
        assert!(table.wrapped.is_some());
        assert_eq!(ed.text(), text);
    }
}
