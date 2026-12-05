//! A cell's content as the table rules see it: its text without padding.
use crate::app::domain::markdown::{GridRow, cell_content};

fn row(line: &str) -> GridRow {
    GridRow::parse(line).unwrap()
}

#[test]
fn cell_content_skips_padding() {
    let padded = row("| apple pie |  | x|\t\ty\t|");
    assert_eq!(cell_content(&padded, 0), Some(2..11));
    assert_eq!(
        cell_content(&padded, 1),
        Some(14..14),
        "blank: after one space"
    );
    assert_eq!(cell_content(&padded, 2), Some(17..18));
    assert_eq!(cell_content(&padded, 3), Some(21..22));
    assert_eq!(cell_content(&row("||"), 0), Some(1..1), "empty");
}
