//! Checked scalar conversions and row grouping shared by row decoders.
use super::{error, invalid, quarantine::damaged};
use crate::app::domain::buffer::{ByteSpan, PieceBuffer};
use std::{collections::HashMap, io};

#[derive(Clone, Copy)]
pub(super) struct MetadataRow<'a>(pub(super) &'a turso::Row);

impl MetadataRow<'_> {
    pub(crate) fn get<T: turso::core::types::FromValue>(&self, index: usize) -> io::Result<T> {
        self.0.get(index).map_err(error)
    }
    pub(crate) fn unsigned(&self, index: usize) -> io::Result<u64> {
        unsigned(self.0.get(index).map_err(error)?)
    }
    pub(crate) fn index(&self, index: usize) -> io::Result<usize> {
        usize::try_from(self.0.get::<i64>(index).map_err(error)?).map_err(invalid)
    }
    pub(crate) fn boolean(&self, index: usize) -> io::Result<bool> {
        boolean(self.0.get(index).map_err(error)?)
    }
    fn optional<T>(
        &self,
        index: usize,
        convert: impl FnOnce(i64) -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        self.0
            .get::<Option<i64>>(index)
            .map_err(error)?
            .map(convert)
            .transpose()
    }
    pub(crate) fn optional_index(&self, index: usize) -> io::Result<Option<usize>> {
        self.optional(index, |value| usize::try_from(value).map_err(invalid))
    }
    pub(crate) fn optional_boolean(&self, index: usize) -> io::Result<Option<bool>> {
        self.optional(index, boolean)
    }
    pub(crate) fn optional_unsigned(&self, index: usize) -> io::Result<Option<u64>> {
        self.optional(index, unsigned)
    }
}

/// Reads a row's columns by explicit index, in the order the decoder lists
/// them, keeping the first error: once a read fails, later reads are skipped
/// and return defaults, and `finish` reports that first error. A decoder thus
/// reports the same error as one `?` per column would.
pub(super) struct CheckedRow<'a> {
    row: MetadataRow<'a>,
    failure: Option<io::Error>,
}

impl<'a> CheckedRow<'a> {
    pub(crate) fn new(row: &'a turso::Row) -> Self {
        Self {
            row: MetadataRow(row),
            failure: None,
        }
    }
    /// Decodes one value unless an earlier read failed.
    pub(crate) fn read<T: Default>(
        &mut self,
        decode: impl FnOnce(MetadataRow<'a>) -> io::Result<T>,
    ) -> T {
        if self.failure.is_some() {
            return T::default();
        }
        decode(self.row).unwrap_or_else(|cause| {
            self.failure = Some(cause);
            T::default()
        })
    }
    pub(crate) fn get<T: turso::core::types::FromValue + Default>(&mut self, index: usize) -> T {
        self.read(|row| row.get(index))
    }
    pub(crate) fn unsigned(&mut self, index: usize) -> u64 {
        self.read(|row| row.unsigned(index))
    }
    pub(crate) fn index(&mut self, index: usize) -> usize {
        self.read(|row| row.index(index))
    }
    pub(crate) fn boolean(&mut self, index: usize) -> bool {
        self.read(|row| row.boolean(index))
    }
    pub(crate) fn optional_unsigned(&mut self, index: usize) -> Option<u64> {
        self.read(|row| row.optional_unsigned(index))
    }
    pub(crate) fn optional_index(&mut self, index: usize) -> Option<usize> {
        self.read(|row| row.optional_index(index))
    }
    /// The decoded value, or the first error.
    pub(crate) fn finish<T>(self, value: T) -> io::Result<T> {
        match self.failure {
            Some(cause) => Err(cause),
            None => Ok(value),
        }
    }
}

pub(super) fn signed(value: u64) -> io::Result<i64> {
    i64::try_from(value).map_err(invalid)
}
pub(super) fn unsigned(value: i64) -> io::Result<u64> {
    u64::try_from(value).map_err(invalid)
}
pub(super) fn boolean(value: i64) -> io::Result<bool> {
    checked_boolean(value, "invalid metadata boolean")
}
/// A stored flag: 0 is false, 1 is true, and any other value is invalid data
/// reported as `message`.
pub(super) fn checked_boolean(value: impl TryInto<u8>, message: &str) -> io::Result<bool> {
    match value.try_into() {
        Ok(0) => Ok(false),
        Ok(1) => Ok(true),
        _ => Err(invalid(message)),
    }
}

/// Groups `(document id, row)` pairs by document, keeping each document's row order.
pub(super) fn group_by_id<T>(rows: Vec<(String, T)>) -> HashMap<String, Vec<T>> {
    let mut grouped: HashMap<String, Vec<T>> = HashMap::new();
    for (id, row) in rows {
        grouped.entry(id).or_default().push(row);
    }
    grouped
}

/// A stored span `[buffer, start_byte, byte_len, char_len]`, where buffer 0 is
/// the original text and any other value the add buffer. Callers reject flags above 1.
pub(super) fn byte_span([buffer, start_byte, byte_len, char_len]: [u64; 4]) -> ByteSpan {
    ByteSpan {
        buffer: if buffer == 0 {
            PieceBuffer::Original
        } else {
            PieceBuffer::Add
        },
        start_byte,
        byte_len,
        char_len,
    }
}

/// Decodes a row that names its document in `id_column`, attributing any
/// decoding failure to that document so it can be quarantined alone.
pub(super) fn document_row<T>(
    r: &turso::Row,
    id_column: usize,
    decode: impl FnOnce(&turso::Row) -> io::Result<T>,
) -> io::Result<(String, T)> {
    let id = r.get::<String>(id_column).map_err(error)?;
    let row = decode(r).map_err(|e| damaged(&id, e))?;
    Ok((id, row))
}

#[cfg(test)]
mod tests {
    use super::super::{
        Database, content::decode_storage_block, document_rows::DocumentRow,
        history::decode_history_row, test_fixture::database,
    };
    use futures_lite::future::block_on;
    use std::io::{self, ErrorKind};

    /// A valid `documents` row as SQL literals, in `COLUMNS` order.
    const DOCUMENT: [&str; 36] = [
        "'a'",
        "1",
        "'a'",
        "NULL",
        "NULL",
        "'a'",
        "0",
        "0",
        "0",
        "0",
        "0",
        "0",
        "'UTF-8'",
        "0",
        "'default'",
        "'lf'",
        "'lf'",
        "0",
        "0",
        "0",
        "1",
        "0",
        "1",
        "NULL",
        "NULL",
        "NULL",
        "NULL",
        "0",
        "0",
        "0",
        "NULL",
        "NULL",
        "NULL",
        "NULL",
        "0",
        "NULL",
    ];
    /// A valid history row: seq through packed_spans.
    const HISTORY: [&str; 16] = [
        "1", "0", "0", "1", "'edit'", "'a'", "1", "0", "0", "0", "0", "0", "0", "0", "0", "NULL",
    ];
    /// A valid storage block: buffer through ends_with_lf.
    const BLOCK: [&str; 10] = ["0", "0", "0", "1", "zeroblob(32)", "1", "1", "0", "1", "0"];
    const RANGE: &str = "too small to fit in target type";

    async fn read<T>(
        db: &Database,
        row: &[&str],
        changes: &[(usize, &'static str)],
        decode: impl FnMut(&turso::Row) -> io::Result<T>,
    ) -> io::Result<T> {
        let mut row = row.to_vec();
        for &(index, value) in changes {
            row[index] = value;
        }
        let sql = format!("SELECT {}", row.join(","));
        db.query_collect(&sql, (), decode)
            .await
            .map(|mut rows| rows.pop().unwrap())
    }

    /// Each case corrupts columns and names the reported error: a conversion
    /// failure from the engine (`None`) or the decoder's own message.
    fn assert_first_error<T>(result: io::Result<T>, expected: Option<&str>, case: &str) {
        let Err(cause) = result else {
            panic!("{case}: decoded a corrupt row");
        };
        match expected {
            None => assert_eq!(cause.kind(), ErrorKind::Other, "{case}: {cause}"),
            Some(message) => {
                assert_eq!(cause.kind(), ErrorKind::InvalidData, "{case}: {cause}");
                assert!(cause.to_string().contains(message), "{case}: {cause}");
            }
        }
    }

    /// Wrong values written into a row, and the reported error.
    type Case<'a> = (&'a [(usize, &'static str)], Option<&'a str>);

    /// Decodes `row` intact, then once per case with its changes applied.
    async fn check_cases<T>(
        db: &Database,
        row: &[&str],
        cases: &[Case<'_>],
        mut decode: impl FnMut(&turso::Row) -> io::Result<T>,
    ) {
        assert!(read(db, row, &[], &mut decode).await.is_ok());
        for &(changes, expected) in cases {
            let result = read(db, row, changes, &mut decode).await;
            assert_first_error(result, expected, &format!("{changes:?}"));
        }
    }

    #[test]
    fn document_rows_report_the_first_wrong_column_in_each_position_class() {
        let cases: [Case; 11] = [
            (&[(0, "1")], None),
            (&[(3, "1")], None),
            (&[(1, "-1")], Some(RANGE)),
            (&[(6, "2")], Some("invalid metadata boolean")),
            (&[(23, "-1")], Some(RANGE)),
            (&[(16, "'bogus'")], Some("unknown variant")),
            (&[(28, "32")], Some("invalid document flags")),
            (&[(30, "-1")], Some(RANGE)),
            (&[(6, "2"), (1, "-1")], Some(RANGE)),
            // The analysis group reads its flags before the line ending.
            (
                &[(16, "'bogus'"), (28, "32")],
                Some("invalid document flags"),
            ),
            (&[(34, "2"), (30, "-1")], Some(RANGE)),
        ];
        block_on(async {
            let (_root, db) = database().await;
            check_cases(&db, &DOCUMENT, &cases, DocumentRow::read).await;
        });
    }

    #[test]
    fn history_rows_report_the_first_wrong_column_in_each_position_class() {
        let cases: [Case; 6] = [
            (&[(5, "1")], None),
            (&[(0, "-1")], Some(RANGE)),
            (&[(4, "'bogus'")], Some("unknown variant")),
            (&[(6, "2")], Some("invalid history boolean")),
            (&[(8, "-1")], Some(RANGE)),
            (&[(6, "2"), (1, "-1")], Some(RANGE)),
        ];
        block_on(async {
            let (_root, db) = database().await;
            check_cases(&db, &HISTORY, &cases, decode_history_row).await;
        });
    }

    #[test]
    fn storage_block_rows_report_the_first_wrong_column_in_each_position_class() {
        let cases: [Case; 7] = [
            (&[(3, "'x'")], None),
            (&[(0, "2")], Some("invalid text section")),
            (&[(2, "-1")], Some(RANGE)),
            (&[(4, "zeroblob(31)")], Some("bad text checksum")),
            (&[(8, "2")], Some("invalid metadata boolean")),
            (&[(9, "2"), (0, "2")], Some("invalid text section")),
            // The chunk id is read after the metrics.
            (&[(3, "'x'"), (8, "2")], Some("invalid metadata boolean")),
        ];
        block_on(async {
            let (_root, db) = database().await;
            let store = db.chunk_store().unwrap();
            let block = |r: &turso::Row| decode_storage_block(r, 0, &store, 1);
            check_cases(&db, &BLOCK, &cases, block).await;
        });
    }
}
