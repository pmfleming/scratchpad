//! Bounded multi-row inserts for new records inside the existing transaction.
use super::Database;
use std::io;

/// Rows of one statement.
const ROWS: usize = 32;
/// Text and blob bytes after which a statement takes no further row. A tail
/// can be 256 KiB, so rows alone would not bound the copies held here.
const BYTES: usize = 1024 * 1024;

fn body_bytes(value: &turso::Value) -> usize {
    match value {
        turso::Value::Text(text) => text.len(),
        turso::Value::Blob(blob) => blob.len(),
        _ => 0,
    }
}

impl Database {
    /// Inserts the rows in their order. At most `ROWS` rows, and `BYTES` bytes
    /// before the last of them, are copied into parameters at once.
    pub(super) async fn insert_rows<const N: usize>(
        &self,
        prefix: &str,
        rows: impl IntoIterator<Item = io::Result<[Result<turso::Value, turso::Error>; N]>>,
    ) -> io::Result<()> {
        let mut pending = Vec::with_capacity(ROWS * N);
        let mut bytes = 0;
        for row in rows {
            for value in row? {
                let value = value.map_err(super::error)?;
                bytes += body_bytes(&value);
                pending.push(value);
            }
            if pending.len() == ROWS * N || bytes >= BYTES {
                self.insert_pending::<N>(prefix, std::mem::take(&mut pending))
                    .await?;
                pending = Vec::with_capacity(ROWS * N);
                bytes = 0;
            }
        }
        self.insert_pending::<N>(prefix, pending).await
    }

    /// Power-of-two statements bound the number of cached VM shapes
    /// independently of the number and size of the rows.
    async fn insert_pending<const N: usize>(
        &self,
        prefix: &str,
        mut pending: Vec<turso::Value>,
    ) -> io::Result<()> {
        while !pending.is_empty() {
            // `pending` holds whole rows, so there is at least one; take the
            // largest power-of-two prefix of them.
            let rows = (pending.len() / N).isolate_highest_one();
            let tail = pending.split_off(rows * N);
            self.insert_values(prefix, N, pending).await?;
            pending = tail;
        }
        Ok(())
    }

    async fn insert_values(
        &self,
        prefix: &str,
        width: usize,
        values: Vec<turso::Value>,
    ) -> io::Result<()> {
        let row = format!("({})", vec!["?"; width].join(","));
        let sql = format!(
            "{prefix} VALUES{}",
            vec![row; values.len() / width].join(",")
        );
        self.execute_cached(&sql, turso::params_from_iter(values))
            .await
    }
}
