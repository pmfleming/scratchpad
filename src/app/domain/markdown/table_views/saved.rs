//! How a document's tables are shown, as the session keeps it.
//!
//! The file may have changed before it is opened again, so each table is
//! kept with what tells it from the others: the names of its columns and the
//! lines around its header ([`Marks`]), as short hashes of their text.
//! `placing` finds the tables again by them.
use super::super::table::{TableRow, delimiter_cells, table_row};
use super::super::table_locator::MAX_TABLE_COLUMNS;
use super::{MAX_TABLES, TableView};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Lines above a header looked at for one that is not blank.
const LINES_ABOVE: usize = 3;

/// The widest column kept, in widths of the pane.
const MAX_SHARE: f32 = 1_000.0;

/// Reads a document line, without its line break: `None` past the end, for a
/// line too long for a table, and when it cannot be read.
pub(crate) type ReadLine<'a> = dyn FnMut(usize) -> Option<String> + 'a;

/// What tells a table from the others of its document.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Marks {
    /// Its columns' names.
    #[serde(default)]
    pub(super) names: Vec<u32>,
    /// The nearest line above it that is not blank, such as its heading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    above: Option<u32>,
    /// Its first body row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    row: Option<u32>,
}

impl Marks {
    /// Those of the table with its header on line `header`; `None` if there
    /// is none, or it cannot be read.
    pub(super) fn read(read: &mut ReadLine<'_>, header: usize) -> Option<Self> {
        let text = read(header)?;
        let row = table_row(&text)?;
        if delimiter_cells(&read(header + 1)?)? != row.cells.len() {
            return None;
        }
        let names = cells(&text, &row).map(|cell| mark([cell])).collect();
        let mut above = (header.saturating_sub(LINES_ABOVE)..header).rev();
        let above = above.find_map(|line| read(line).filter(|text| !text.trim().is_empty()));
        let body = read(header + 2);
        let body = body
            .as_deref()
            .and_then(|text| Some((text, table_row(text)?)));
        Some(Self {
            names,
            above: above.map(|text| mark([text.trim()])),
            row: body.map(|(text, row)| mark(cells(text, &row))),
        })
    }

    /// How many of the lines around it are the same as those of `other`.
    pub(super) fn same_around(&self, other: &Self) -> usize {
        usize::from(self.above.is_some() && self.above == other.above)
            + usize::from(self.row.is_some() && self.row == other.row)
    }
}

/// The texts of the cells of `row`, the row in `line`, without padding.
fn cells<'a>(line: &'a str, row: &'a TableRow) -> impl Iterator<Item = &'a str> {
    let cell = |bytes: std::ops::Range<usize>| line.get(bytes).unwrap_or_default().trim();
    row.cells.iter().map(move |found| cell(found.bytes.clone()))
}

/// Names `texts`, the same in every version of the program.
fn mark<'a>(texts: impl IntoIterator<Item = &'a str>) -> u32 {
    let mut hasher = blake3::Hasher::new();
    for text in texts {
        hasher.update(text.as_bytes());
        hasher.update(&[0]);
    }
    let hash = hasher.finalize();
    let [a, b, c, d, ..] = *hash.as_bytes();
    u32::from_le_bytes([a, b, c, d])
}

/// How one table is shown, and where it was.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SavedTable {
    pub(super) line: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) wrap: Option<bool>,
    /// One for each of its columns, or none.
    #[serde(default, rename = "shares", skip_serializing_if = "Vec::is_empty")]
    pub(super) widths: Vec<Option<f32>>,
    #[serde(flatten)]
    pub(super) marks: Marks,
}

impl SavedTable {
    pub(super) fn of(table: &TableView) -> Self {
        let widths = if table.marks.names.is_empty() {
            &table.widths
        } else {
            table.widths(table.marks.names.len())
        };
        Self {
            line: table.first_line + table.lost.unwrap_or_default(),
            wrap: table.wrap,
            widths: widths.to_vec(),
            marks: table.marks.clone(),
        }
    }

    /// What was read, with widths a column can have.
    fn checked(mut self) -> Self {
        for width in &mut self.widths {
            *width = width
                .filter(|width| width.is_finite())
                .map(|width| width.clamp(0.0, MAX_SHARE));
        }
        self
    }
}

/// How the tables of a document are shown, for those the user changed. Cheap
/// to copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "Vec<SavedTable>", into = "Vec<SavedTable>")]
pub(crate) struct SavedTables(Arc<Vec<SavedTable>>);

impl SavedTables {
    /// `None` if there are none.
    pub(super) fn new(mut tables: Vec<SavedTable>) -> Option<Self> {
        tables.truncate(MAX_TABLES);
        (!tables.is_empty()).then(|| Self(Arc::new(tables)))
    }

    pub(super) fn tables(&self) -> &[SavedTable] {
        &self.0
    }

    /// The table with its header on line `line` wrapped, or not, whatever word
    /// wrap says.
    #[must_use]
    pub(crate) fn wrapping(line: usize, wrap: bool) -> Self {
        Self(Arc::new(vec![SavedTable {
            line,
            wrap: Some(wrap),
            widths: Vec::new(),
            marks: Marks::default(),
        }]))
    }

    /// The form the session database keeps.
    #[must_use]
    pub(crate) fn to_json(&self) -> Option<String> {
        serde_json::to_string(self).ok()
    }

    /// Reads that form. How tables are shown is no reason to refuse a
    /// document: `None` if it is damaged.
    #[must_use]
    pub(crate) fn from_json(json: &str) -> Option<Self> {
        serde_json::from_str(json).ok()
    }
}

impl From<Vec<SavedTable>> for SavedTables {
    fn from(tables: Vec<SavedTable>) -> Self {
        let possible = |table: &SavedTable| {
            table.widths.len() <= MAX_TABLE_COLUMNS && table.marks.names.len() <= MAX_TABLE_COLUMNS
        };
        let tables = tables.into_iter().filter(possible).take(MAX_TABLES);
        Self(Arc::new(tables.map(SavedTable::checked).collect()))
    }
}

impl From<SavedTables> for Vec<SavedTable> {
    fn from(tables: SavedTables) -> Self {
        Arc::unwrap_or_clone(tables.0)
    }
}
