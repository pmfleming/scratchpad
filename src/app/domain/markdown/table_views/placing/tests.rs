use super::{Marks, Placing, SavedTables, TableViews};
use crate::app::domain::TextDocument;

type Found = Vec<(usize, Vec<Option<f32>>)>;

/// The saved form of the tables of `text` with their headers on the lines
/// and their columns as wide as `tables` says.
fn saved(text: &str, tables: &[(usize, &[f32])]) -> SavedTables {
    let mut views = TableViews::at(text.matches('\n').count());
    for (line, widths) in tables {
        let columns = widths.iter().map(|width| Some(*width)).enumerate();
        views.set_widths(*line, widths.len(), columns);
        views.set_wrap(*line, true);
    }
    let mut read = |line: usize| text.split('\n').nth(line).map(str::to_owned);
    let saved = views.save(None, &mut read).unwrap();
    // As it comes back from the database.
    let read_back = SavedTables::from_json(&saved.to_json().unwrap()).unwrap();
    assert_eq!(read_back, saved);
    read_back
}

/// The tables of `saved` in `text`: header lines and widths, in the order of
/// the lines, and how many are not there.
fn placed(saved: &SavedTables, text: &str) -> (Found, usize) {
    let snapshot = TextDocument::new(text.to_owned()).snapshot();
    let mut placing = Placing::new(saved.clone());
    let mut steps = 0;
    let placed = loop {
        if let Some(placed) = placing.step(&snapshot, 1 << 20) {
            break placed;
        }
        steps += 1;
        assert!(steps < 100, "it ends");
    };
    let absent = placed.absent.len();
    let mut views = TableViews::at(placed.newlines);
    views.place(placed, &[]);
    let tables = views.tables.iter().map(|table| {
        assert_eq!(table.wrap(), Some(true));
        (table.first_line, table.widths.clone())
    });
    let mut tables: Found = tables.collect();
    tables.sort_by_key(|(line, _)| *line);
    (tables, absent)
}

fn set(widths: &[f32]) -> Vec<Option<f32>> {
    widths.iter().copied().map(Some).collect()
}

const FRUIT: &str =
    "| Name | Colour | Price |\n|---|---|---|\n| Apple | red | 2 |\n| Pear | green | 3 |\n";
const TOOLS: &str = "| Tool | Use |\n|---|---|\n| Saw | wood |\n";

fn two_tables() -> (String, SavedTables) {
    let text = format!("# Fruit\n\n{FRUIT}\n# Tools\n\n{TOOLS}\nThe end.\n");
    let saved = saved(&text, &[(2, &[5.0, 6.0, 7.0]), (9, &[8.0, 9.0])]);
    (text, saved)
}

#[test]
fn an_unchanged_file_shows_its_tables_as_they_were_and_is_not_searched() {
    let _metrics = crate::app::capacity_metrics::markdown_work_guard();
    let (text, saved) = two_tables();
    let as_saved = vec![(2, set(&[5.0, 6.0, 7.0])), (9, set(&[8.0, 9.0]))];
    assert_eq!(placed(&saved, &text), (as_saved, 0));
    let document = TextDocument::new(text);
    let first = Placing::new(saved).step(&document.snapshot(), 1);
    assert!(first.is_some(), "one step");
}

#[test]
fn a_table_is_found_where_it_went() {
    let _metrics = crate::app::capacity_metrics::markdown_work_guard();
    let (text, saved) = two_tables();
    // Lines above it, one table less, the tables in another order.
    let moved = "A line\n".repeat(3000) + &text;
    let expected = vec![(3002, set(&[5.0, 6.0, 7.0])), (3009, set(&[8.0, 9.0]))];
    assert_eq!(placed(&saved, &moved), (expected, 0));
    let swapped = format!("# Tools\n\n{TOOLS}\n# Fruit\n\n{FRUIT}");
    let expected = vec![(2, set(&[8.0, 9.0])), (8, set(&[5.0, 6.0, 7.0]))];
    assert_eq!(placed(&saved, &swapped), (expected, 0));
    let fewer = format!("# Tools\n\n{TOOLS}");
    assert_eq!(placed(&saved, &fewer), (vec![(2, set(&[8.0, 9.0]))], 1));
    // Not in code, nor as a line of text.
    let code = format!("```\n{TOOLS}```\n\n| Tool | Use |\n");
    assert_eq!(placed(&saved, &code), (vec![], 2));
}

#[test]
fn widths_stay_with_the_names_of_the_columns() {
    let _metrics = crate::app::capacity_metrics::markdown_work_guard();
    let (_, saved) = two_tables();
    let table = |header: &str, columns: usize| {
        let row = "| x ".repeat(columns);
        format!("Intro\n\n{header}\n{}|\n{row}|\n", "|---".repeat(columns))
    };
    for (header, expected) in [
        (
            "| Price | Name | Colour |",
            vec![Some(7.0), Some(5.0), Some(6.0)],
        ),
        ("| Name | Price |", vec![Some(5.0), Some(7.0)]),
        (
            "|   Name | Origin | Colour | Price |",
            vec![Some(5.0), None, Some(6.0), Some(7.0)],
        ),
        // Renamed in place.
        ("| Name | Shade | Price |", set(&[5.0, 6.0, 7.0])),
    ] {
        let text = table(header, expected.len());
        assert_eq!(placed(&saved, &text), (vec![(2, expected)], 1), "{header}");
    }
    // Another table: less than half of its columns are known.
    for header in ["| Name | Age | City |", "| Name | A | B | C | D |"] {
        let columns = header.matches('|').count() - 1;
        assert_eq!(placed(&saved, &table(header, columns)), (vec![], 2));
    }
}

/// Every column renamed, but under the same heading with the same rows.
#[test]
fn a_table_is_known_by_the_lines_around_it() {
    let _metrics = crate::app::capacity_metrics::markdown_work_guard();
    let (text, saved) = two_tables();
    let renamed = text.replace("| Name | Colour | Price |", "| Nom | Couleur | Prix |");
    let expected = vec![(2, set(&[5.0, 6.0, 7.0])), (9, set(&[8.0, 9.0]))];
    assert_eq!(placed(&saved, &renamed), (expected, 0));
}

/// Tables with the same columns are told apart by the headings above them.
#[test]
fn alike_tables_are_told_apart() {
    let _metrics = crate::app::capacity_metrics::markdown_work_guard();
    let of = |names: &[&str]| {
        names.iter().fold(String::new(), |text, name| {
            format!("{text}## {name}\n\n{FRUIT}\n")
        })
    };
    let text = of(&["One", "Two", "Three"]);
    let saved = saved(&text, &[(9, &[5.0, 6.0, 7.0])]);
    // Now where "Two" was is another.
    let more = of(&["Zero", "One", "Two", "Three"]);
    let widths = set(&[5.0, 6.0, 7.0]);
    assert_eq!(placed(&saved, &more), (vec![(16, widths.clone())], 0));
    let without = of(&["Zero", "One", "Three"]);
    let nearest = vec![(9, widths)];
    assert_eq!(placed(&saved, &without), (nearest, 0));
}

#[test]
fn damaged_settings_are_left_out() {
    assert_eq!(SavedTables::from_json("{"), None);
    assert_eq!(SavedTables::from_json("null"), None);
    let odd = SavedTables::from_json(
        r#"[{"line":2,"shares":[-4.0,null,1e30],"names":[1,2,3]},{"line":4,"later":true}]"#,
    )
    .unwrap();
    assert_eq!(odd.tables()[0].widths, [Some(0.0), None, Some(1_000.0)]);
    let many = format!(r#"[{{"line":2,"shares":[{}1]}}]"#, "1,".repeat(200));
    assert!(SavedTables::from_json(&many).unwrap().tables().is_empty());
}

#[test]
fn marks_do_not_depend_on_padding() {
    let read = |text: &'static str| {
        Marks::read(&mut |line| text.split('\n').nth(line).map(str::to_owned), 1)
    };
    let one = read("Above\n|a|b|\n|-|-|\n|1|2|");
    assert!(one.is_some());
    assert_eq!(one, read("Above  \n|  a | b   |\n|:---|---:|\n| 1 |  2 |"));
    assert_ne!(one, read("Above\n|a|c|\n|-|-|\n|1|2|"));
    assert_eq!(read("Above\n|a|b|\n|-|\n"), None);
}
