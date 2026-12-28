//! Stable layouts shared by live and closed owners, with independent view rows.
use super::{
    Database,
    document_rows::{DocumentRow, signed},
    error, invalid,
    rows::MetadataRow,
};
use crate::app::{
    domain::{CharCursor, CursorRange},
    services::session_store::{
        model::{SessionBuffer, SessionTab, SessionView},
        validation,
    },
};
use std::{collections::HashMap, io};
use turso::params;

pub(super) const SCHEMA: &str = "
CREATE TABLE session_state(id INTEGER PRIMARY KEY CHECK(id=1), tab_count INTEGER NOT NULL CHECK(tab_count>=0), active_tab_index INTEGER NOT NULL CHECK(active_tab_index>=0), active_surface TEXT NOT NULL CHECK(active_surface IN ('workspace','settings'))) STRICT;
CREATE TABLE layouts(id INTEGER PRIMARY KEY CHECK(id>0), active_view_id INTEGER NOT NULL CHECK(active_view_id>0), root_pane TEXT NOT NULL) STRICT;
CREATE TABLE tabs(position INTEGER PRIMARY KEY CHECK(position>=0), layout_id INTEGER NOT NULL UNIQUE REFERENCES layouts(id)) STRICT;
CREATE TABLE layout_documents(layout_id INTEGER NOT NULL REFERENCES layouts(id) ON DELETE CASCADE, ordinal INTEGER NOT NULL CHECK(ordinal>=0), buffer_id INTEGER NOT NULL CHECK(buffer_id>0), document_id TEXT NOT NULL REFERENCES documents(id), PRIMARY KEY(layout_id,ordinal), UNIQUE(layout_id,document_id), UNIQUE(layout_id,buffer_id)) STRICT;
CREATE INDEX layout_document_lookup ON layout_documents(document_id,layout_id);
CREATE TABLE layout_views(layout_id INTEGER NOT NULL REFERENCES layouts(id) ON DELETE CASCADE, ordinal INTEGER NOT NULL CHECK(ordinal>=0), id INTEGER NOT NULL CHECK(id>0), buffer_id INTEGER NOT NULL CHECK(buffer_id>0), show_line_numbers INTEGER NOT NULL CHECK(show_line_numbers IN (0,1)), zoom_factor REAL NOT NULL, primary_index INTEGER, primary_next INTEGER CHECK(primary_next IN (0,1)), secondary_index INTEGER, secondary_next INTEGER CHECK(secondary_next IN (0,1)), CHECK((primary_index IS NULL)=(primary_next IS NULL) AND (primary_index IS NULL)=(secondary_index IS NULL) AND (primary_index IS NULL)=(secondary_next IS NULL)), PRIMARY KEY(layout_id,ordinal), UNIQUE(layout_id,id)) STRICT;
CREATE INDEX layout_views_id ON layout_views(id);";

/// The tabs shown at reading width. A table of its own: a build from before it
/// goes on writing the views, whose columns it does not name.
pub(super) const READING_WIDTHS: &str = "CREATE TABLE IF NOT EXISTS reading_widths(layout_id INTEGER PRIMARY KEY REFERENCES layouts(id) ON DELETE CASCADE) STRICT;";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct StateRow {
    pub(crate) tab_count: usize,
    pub(crate) active_tab_index: usize,
    pub(crate) active_surface: String,
}
#[derive(Clone, PartialEq)]
pub(in crate::app::services::session_store) struct LayoutRow {
    pub(crate) id: u64,
    pub(crate) active_view_id: u64,
    pub(crate) root_pane: String,
    pub(crate) documents: Vec<(u64, String)>,
    pub(crate) views: Vec<SessionView>,
}
impl LayoutRow {
    pub(crate) fn capture(tab: &SessionTab) -> io::Result<Self> {
        validation::validate_tab(tab)?;
        if tab.layout_id == 0 {
            return Err(invalid("missing tab layout ID"));
        }
        Ok(Self {
            id: tab.layout_id,
            active_view_id: tab.active_view_id,
            root_pane: serde_json::to_string(&tab.root_pane).map_err(invalid)?,
            documents: tab
                .buffers
                .iter()
                .map(|b| (b.id, b.temp_id.clone()))
                .collect(),
            views: tab.views.clone(),
        })
    }
    fn reading_width(&self) -> bool {
        self.views.iter().any(|view| view.reading_width)
    }
    pub(crate) fn estimated_bytes(&self) -> usize {
        32 + self.root_pane.len()
            + self
                .documents
                .iter()
                .map(|(_, id)| 32 + id.len())
                .sum::<usize>()
            + 80 * self.views.len()
    }
}
impl Database {
    pub(super) async fn read_layouts(&self, ids: &[u64]) -> io::Result<HashMap<u64, SessionTab>> {
        let ids = serde_json::to_string(
            &ids.iter()
                .map(|&id| signed(id))
                .collect::<io::Result<Vec<_>>>()?,
        )
        .map_err(invalid)?;
        let mut tabs: HashMap<_, _> = self.query_collect(
            "SELECT id,active_view_id,root_pane FROM layouts WHERE id IN (SELECT value FROM json_each(?))",
            [ids.as_str()], read_layout,
        ).await?.into_iter().collect();
        let columns = super::document_rows::COLUMNS
            .split(',')
            .map(|s| format!("d.{s}"))
            .collect::<Vec<_>>()
            .join(",");
        // Decode each owner directly. This avoids a second document map, cloning
        // every DocumentRow, and an extra query; LEFT JOIN rejects missing rows.
        let documents = self.query_collect(
            &format!("SELECT {columns},l.layout_id,l.ordinal,l.buffer_id FROM layout_documents l LEFT JOIN documents d ON d.id=l.document_id WHERE l.layout_id IN (SELECT value FROM json_each(?)) ORDER BY l.layout_id,l.ordinal"),
            [ids.as_str()], read_layout_document,
        ).await?;
        attach(
            &mut tabs,
            documents,
            |tab| &mut tab.buffers,
            ["document has no layout", "noncontiguous layout documents"],
        )?;
        let views = self.query_collect(
            "SELECT layout_id,ordinal,id,buffer_id,show_line_numbers,zoom_factor,primary_index,primary_next,secondary_index,secondary_next FROM layout_views WHERE layout_id IN (SELECT value FROM json_each(?)) ORDER BY layout_id,ordinal",
            [ids.as_str()], read_view,
        ).await?;
        attach(
            &mut tabs,
            views,
            |tab| &mut tab.views,
            ["view has no layout", "noncontiguous layout views"],
        )?;
        let reading = "SELECT layout_id FROM reading_widths";
        for id in self
            .query_collect(reading, (), |row| MetadataRow(row).unsigned(0))
            .await?
        {
            for view in tabs.get_mut(&id).into_iter().flat_map(|tab| &mut tab.views) {
                view.reading_width = true;
            }
        }
        for tab in tabs.values() {
            validation::validate_tab(tab)?;
        }
        Ok(tabs)
    }

    pub(super) async fn insert_layouts(&self, rows: &[&LayoutRow]) -> io::Result<()> {
        self.insert_rows(
            "INSERT INTO layouts",
            rows.iter().map(|row| {
                Ok(params![
                    signed(row.id)?,
                    signed(row.active_view_id)?,
                    row.root_pane.as_str()
                ])
            }),
        )
        .await?;
        self.insert_rows(
            "INSERT INTO layout_documents",
            rows.iter().flat_map(|row| {
                row.documents
                    .iter()
                    .enumerate()
                    .map(|(index, (buffer, id))| {
                        Ok(params![
                            signed(row.id)?,
                            i64::try_from(index).map_err(invalid)?,
                            signed(*buffer)?,
                            id.as_str()
                        ])
                    })
            }),
        )
        .await?;
        self.insert_rows(
            "INSERT INTO layout_views",
            rows.iter().flat_map(|row| {
                row.views
                    .iter()
                    .enumerate()
                    .map(|(index, view)| view_values(row.id, index, view))
            }),
        )
        .await?;
        let reading = rows.iter().filter(|row| row.reading_width());
        self.insert_rows(
            "INSERT INTO reading_widths",
            reading.map(|row| Ok(params![signed(row.id)?])),
        )
        .await
    }

    pub(super) async fn read_stored_tab(&self, id: u64) -> io::Result<SessionTab> {
        self.read_layouts(&[id])
            .await?
            .remove(&id)
            .ok_or_else(|| invalid("saved tab layout missing"))
    }

    pub(super) async fn write_layout(&self, row: &LayoutRow) -> io::Result<()> {
        let old = self.layout_cache.get(&row.id);
        if old.is_none_or(|old| {
            old.active_view_id != row.active_view_id || old.root_pane != row.root_pane
        }) {
            self.execute_cached("INSERT INTO layouts VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET active_view_id=excluded.active_view_id,root_pane=excluded.root_pane",params![signed(row.id)?,signed(row.active_view_id)?,row.root_pane.as_str()]).await?;
        }
        if old.is_none_or(|old| old.documents != row.documents) {
            self.replace_layout_documents(row).await?;
        }
        let reading = row.reading_width();
        if old.map(LayoutRow::reading_width) != Some(reading) {
            let sql = if reading {
                "INSERT OR IGNORE INTO reading_widths VALUES(?)"
            } else {
                "DELETE FROM reading_widths WHERE layout_id=?"
            };
            self.execute_cached(sql, [signed(row.id)?]).await?;
        }
        self.write_layout_views(row, old.map(|old| old.views.as_slice()))
            .await
    }
    async fn replace_layout_documents(&self, row: &LayoutRow) -> io::Result<()> {
        self.execute_cached(
            "DELETE FROM layout_documents WHERE layout_id=?",
            [signed(row.id)?],
        )
        .await?;
        for (index, (buffer, id)) in row.documents.iter().enumerate() {
            self.execute_cached(
                "INSERT INTO layout_documents VALUES(?,?,?,?)",
                params![
                    signed(row.id)?,
                    i64::try_from(index).map_err(invalid)?,
                    signed(*buffer)?,
                    id.as_str()
                ],
            )
            .await?;
        }
        Ok(())
    }
    /// Deletes the rows whose view changes before upserting changed views:
    /// view IDs are unique within a layout, including reorder.
    async fn write_layout_views(
        &self,
        row: &LayoutRow,
        old: Option<&[SessionView]>,
    ) -> io::Result<()> {
        for index in replaced_view_ordinals(old, &row.views) {
            self.execute_cached(
                "DELETE FROM layout_views WHERE layout_id=? AND ordinal=?",
                params![signed(row.id)?, i64::try_from(index).map_err(invalid)?],
            )
            .await?;
        }
        for (index, view) in row.views.iter().enumerate() {
            if old.and_then(|old| old.get(index)) == Some(view) {
                continue;
            }
            self.execute_cached("INSERT INTO layout_views VALUES(?,?,?,?,?,?,?,?,?,?) ON CONFLICT(layout_id,ordinal) DO UPDATE SET id=excluded.id,buffer_id=excluded.buffer_id,show_line_numbers=excluded.show_line_numbers,zoom_factor=excluded.zoom_factor,primary_index=excluded.primary_index,primary_next=excluded.primary_next,secondary_index=excluded.secondary_index,secondary_next=excluded.secondary_next", view_values(row.id, index, view)?).await?;
        }
        Ok(())
    }
}

/// Ordinals, ascending, whose stored view ID differs from the new one,
/// including ordinals present on one side only.
fn replaced_view_ordinals<'a>(
    old: Option<&'a [SessionView]>,
    new: &'a [SessionView],
) -> impl Iterator<Item = usize> + 'a {
    let len = old.map_or(new.len(), <[SessionView]>::len).max(new.len());
    (0..len).filter(move |&index| {
        old.and_then(|old| old.get(index)).map(|v| v.id) != new.get(index).map(|v| v.id)
    })
}

/// Appends `(layout_id, ordinal, item)` rows to their layouts' `items`, which
/// must arrive in ordinal order. `[missing, gap]` are the errors for a row
/// without a requested layout and for an ordinal out of sequence.
fn attach<T>(
    tabs: &mut HashMap<u64, SessionTab>,
    rows: Vec<(u64, usize, T)>,
    items: impl Fn(&mut SessionTab) -> &mut Vec<T>,
    [missing, gap]: [&str; 2],
) -> io::Result<()> {
    for (id, ordinal, item) in rows {
        let items = items(tabs.get_mut(&id).ok_or_else(|| invalid(missing))?);
        if ordinal != items.len() {
            return Err(invalid(gap));
        }
        items.push(item);
    }
    Ok(())
}

/// A layout's document row: the document columns, then `layout_id`, `ordinal`
/// and `buffer_id`.
fn read_layout_document(row: &turso::Row) -> io::Result<(u64, usize, SessionBuffer)> {
    let checked = MetadataRow(row);
    let offset = row.column_count() - 3;
    let mut buffer = DocumentRow::read(row)?.into_buffer()?;
    buffer.id = checked.unsigned(offset + 2)?;
    Ok((
        checked.unsigned(offset)?,
        checked.index(offset + 1)?,
        buffer,
    ))
}

fn read_layout(row: &turso::Row) -> io::Result<(u64, SessionTab)> {
    let checked = MetadataRow(row);
    let id = checked.unsigned(0)?;
    Ok((
        id,
        SessionTab {
            layout_id: id,
            buffers: Vec::new(),
            active_view_id: checked.unsigned(1)?,
            root_pane: serde_json::from_str(&row.get::<String>(2).map_err(error)?)
                .map_err(invalid)?,
            views: Vec::new(),
        },
    ))
}

pub(super) fn read_view(row: &turso::Row) -> io::Result<(u64, usize, SessionView)> {
    let checked = MetadataRow(row);
    let selection = match (
        checked.optional_index(6)?,
        checked.optional_boolean(7)?,
        checked.optional_index(8)?,
        checked.optional_boolean(9)?,
    ) {
        (None, None, None, None) => None,
        (Some(primary), Some(primary_next), Some(secondary), Some(secondary_next)) => {
            Some(CursorRange {
                primary: CharCursor {
                    index: primary,
                    prefer_next_row: primary_next,
                },
                secondary: CharCursor {
                    index: secondary,
                    prefer_next_row: secondary_next,
                },
            })
        }
        _ => return Err(invalid("incomplete saved cursor")),
    };
    let zoom = row.get::<f64>(5).map_err(error)? as f32;
    if !zoom.is_finite() || zoom <= 0.0 {
        return Err(invalid("invalid zoom"));
    }
    Ok((
        checked.unsigned(0)?,
        checked.index(1)?,
        SessionView {
            id: checked.unsigned(2)?,
            buffer_id: checked.unsigned(3)?,
            show_line_numbers: checked.boolean(4)?,
            reading_width: false,
            zoom_factor: zoom,
            selection,
        },
    ))
}

fn view_values(
    layout: u64,
    index: usize,
    view: &SessionView,
) -> io::Result<[Result<turso::Value, turso::Error>; 10]> {
    let selection = view.selection;
    let primary = selection
        .map(|s| i64::try_from(s.primary.index).map_err(invalid))
        .transpose()?;
    let secondary = selection
        .map(|s| i64::try_from(s.secondary.index).map_err(invalid))
        .transpose()?;

    Ok(params![
        signed(layout)?,
        i64::try_from(index).map_err(invalid)?,
        signed(view.id)?,
        signed(view.buffer_id)?,
        i64::from(view.show_line_numbers),
        f64::from(view.zoom_factor),
        primary,
        selection.map(|s| i64::from(s.primary.prefer_next_row)),
        secondary,
        selection.map(|s| i64::from(s.secondary.prefer_next_row))
    ])
}

#[cfg(test)]
mod tests {
    use super::{SessionView, replaced_view_ordinals};

    #[test]
    fn ordinals_whose_view_identity_changes_are_replaced() {
        let view = |id| SessionView {
            id,
            buffer_id: 1,
            selection: None,
            show_line_numbers: false,
            reading_width: false,
            zoom_factor: 1.0,
        };
        let three = [view(1), view(2), view(3)];
        let two = [view(1), view(3)];
        let replaced = |old: Option<&[SessionView]>, new| -> Vec<_> {
            replaced_view_ordinals(old, new).collect()
        };
        assert_eq!(replaced(Some(&three), &two), [1, 2]);
        assert_eq!(replaced(Some(&two), &three), [1, 2]);
        assert_eq!(replaced(None, &two), [0, 1]);
        assert!(replaced(Some(&two), &two).is_empty());
    }
}
