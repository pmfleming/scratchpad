//! Optional display text only: never hydrate a document or decode a replay log.
use super::{Database, TimelineKind, TimelineRow, error, invalid};
use crate::app::domain::buffer::HistoryPreview;
use std::io;
use turso::params;

/// The one stored span a preview shows: role 1 inserted or 0 deleted, in
/// buffer 0 (original) or 1 (add), covering bytes `start..end`.
struct PreviewSpan {
    role: i64,
    buffer: i64,
    start: i64,
    len: i64,
    end: i64,
}

impl Database {
    pub(super) async fn timeline_preview(
        &self,
        row: &TimelineRow,
    ) -> io::Result<Option<HistoryPreview>> {
        let TimelineKind::Edit(source) = row.kind else {
            return Ok(None);
        };
        if !HistoryPreview::needed(source, &row.summary) {
            return Ok(None);
        }
        let id = row.cursor.document.as_str();
        let Some(span) = self.preview_span(id, row.cursor.node).await? else {
            return Ok(None);
        };
        let parts = self.preview_parts(id, &span).await?;
        Ok(assemble_preview(&span, parts))
    }
    async fn preview_span(&self, id: &str, node: u64) -> io::Result<Option<PreviewSpan>> {
        // Two rows suffice to reject replacements, multi-range edits and split
        // deletion spans. Packed edits are always larger than this display case.
        let spans = self
            .query_collect(
                "SELECT s.edit,s.part,s.role,s.buffer,s.start_byte,s.byte_len
             FROM history h JOIN history_spans s ON s.temp_id=h.temp_id AND s.seq=h.seq
             WHERE h.temp_id=?1 AND h.seq=?2 AND h.packed_spans IS NULL
             ORDER BY s.edit,s.role,s.part LIMIT 2",
                params![id, i64::try_from(node).map_err(invalid)?],
                read_span_fields,
            )
            .await?;
        Ok(single_span(&spans))
    }
    /// Fetches only the intersecting bytes, including a span crossing sealed
    /// chunks or appended tail segments. SQL substr operates on BLOB bytes.
    /// Even malformed overlapping manifests cannot return unbounded output.
    async fn preview_parts(&self, id: &str, span: &PreviewSpan) -> io::Result<Vec<(i64, Vec<u8>)>> {
        let mut parts = self.query_collect(
            "SELECT max(t.start_byte,?3),
                    substr(b.body,max(?3-t.start_byte,0)+1,min(?4,t.start_byte+c.byte_len)-max(?3,t.start_byte))
             FROM document_text t JOIN chunks c ON c.id=t.chunk_id
             JOIN chunk_bodies b ON b.chunk_id=c.id
             WHERE t.temp_id=?1 AND t.buffer=?2 AND t.start_byte<?4 AND t.start_byte+c.byte_len>?3
             ORDER BY t.position LIMIT 257",
            params![id, span.buffer, span.start, span.end],
            read_preview_part,
        ).await?;
        if span.buffer == 1 {
            parts.extend(self.query_collect(
                "SELECT max(start_byte+offset,?2),
                        substr(body,max(?2-start_byte-offset,0)+1,min(?3,start_byte+offset+length(body))-max(?2,start_byte+offset))
                 FROM document_tail
                 WHERE temp_id=?1 AND start_byte+offset<?3 AND start_byte+offset+length(body)>?2
                 ORDER BY offset LIMIT 257",
                params![id, span.start, span.end],
                read_preview_part,
            ).await?);
        }
        Ok(parts)
    }
}

/// `edit,part,role,buffer,start_byte,byte_len` of one span row.
fn read_span_fields(r: &turso::Row) -> io::Result<[i64; 6]> {
    let mut fields = [0i64; 6];
    for (i, field) in fields.iter_mut().enumerate() {
        *field = r.get(i).map_err(error)?;
    }
    Ok(fields)
}

/// A part's start byte and bytes.
fn read_preview_part(r: &turso::Row) -> io::Result<(i64, Vec<u8>)> {
    Ok((
        r.get::<i64>(0).map_err(error)?,
        r.get::<Vec<u8>>(1).map_err(error)?,
    ))
}

/// The span of an entry whose first edit is a single inserted or deleted
/// span of at most the display size; `None` for anything else.
fn single_span(spans: &[[i64; 6]]) -> Option<PreviewSpan> {
    let [[0, 0, role @ (0 | 1), buffer @ (0 | 1), start, len]] = spans else {
        return None;
    };
    if *start < 0 || !(1..=HistoryPreview::MAX_BYTES as i64).contains(len) {
        return None;
    }
    let end = start.checked_add(*len)?;
    Some(PreviewSpan {
        role: *role,
        buffer: *buffer,
        start: *start,
        len: *len,
        end,
    })
}

/// The span's text, when the parts cover it contiguously and form UTF-8.
fn assemble_preview(span: &PreviewSpan, mut parts: Vec<(i64, Vec<u8>)>) -> Option<HistoryPreview> {
    parts.sort_by_key(|(at, _)| *at);
    let mut bytes = Vec::with_capacity(span.len as usize);
    let mut next = span.start;
    for (at, part) in parts {
        if at != next || part.is_empty() || part.len() > (span.end - next) as usize {
            return None;
        }
        next += part.len() as i64;
        bytes.extend(part);
    }
    if next != span.end {
        return None;
    }
    String::from_utf8(bytes).ok().map(|text| HistoryPreview {
        inserted: span.role == 1,
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::{assemble_preview, single_span};

    #[test]
    fn a_preview_joins_parts_that_cover_its_span_contiguously() {
        let span = single_span(&[[0, 0, 1, 1, 5, 3]]).unwrap();
        let text = |parts: Vec<(i64, &[u8])>| {
            let parts = parts.into_iter().map(|(at, p)| (at, p.to_vec())).collect();
            assemble_preview(&span, parts).map(|preview| (preview.inserted, preview.text))
        };
        assert_eq!(
            text(vec![(6, b"bc"), (5, b"a")]),
            Some((true, "abc".to_owned()))
        );
        for parts in [
            vec![(5, &b"a"[..]), (7, b"c")],
            vec![(5, b"abcd")],
            vec![(5, b"ab")],
            vec![(5, b"a\xff\xfe")],
        ] {
            assert_eq!(text(parts), None);
        }
    }

    #[test]
    fn only_one_bounded_inserted_or_deleted_span_is_previewed() {
        for spans in [
            vec![],
            vec![[0, 0, 1, 1, 5, 3], [0, 1, 0, 1, 8, 1]],
            vec![[1, 0, 1, 1, 5, 3]],
            vec![[0, 0, 2, 1, 5, 3]],
            vec![[0, 0, 1, 1, -1, 3]],
            vec![[0, 0, 1, 1, 5, 0]],
            vec![[0, 0, 1, 1, i64::MAX, 1]],
        ] {
            assert!(single_span(&spans).is_none(), "{spans:?}");
        }
    }
}
