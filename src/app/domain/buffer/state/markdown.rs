//! The document's Markdown edit log follows the buffer's flag.
//!
//! A document logs its edits for a fence index only while Markdown is on
//! (see `TextDocument::take_fence_edits`). A document installed from
//! prepared text (a large paste or replacement, a prepared reload, a
//! recovered result) is a copy made when the work was queued, so it carries
//! the log the buffer had then. If Markdown was switched off meanwhile, that
//! log has no index left to drain it, and every later edit would pay for
//! logging. Installing therefore drops it. With Markdown on, a copy whose log
//! is missing or no longer the index's makes the index's next catch-up start
//! again from line 0, which is what a replaced document needs.
use super::{BufferState, TextDocument};

impl BufferState {
    /// Makes the document's edit log agree with the flag (see the module
    /// documentation). One `Option` write; with Markdown on, nothing.
    pub(crate) fn reconcile_fence_log(&mut self) {
        if !self.markdown {
            self.document.stop_fence_edit_log();
        }
    }
}

/// `document` as a buffer with `markdown` holds it.
pub(super) fn reconciled(mut document: TextDocument, markdown: bool) -> TextDocument {
    if !markdown {
        document.stop_fence_edit_log();
    }
    document
}

#[cfg(test)]
mod tests {
    use crate::app::domain::buffer::{TextDocument, buffer_text_metadata};
    use crate::app::domain::{BufferState, CursorRange, PieceSource};

    fn logging_buffer() -> BufferState {
        let mut buffer = BufferState::new("a.md".into(), "# a\n\nbase\n".into(), None);
        buffer.markdown = true;
        buffer.document_mut().start_fence_edit_log();
        buffer
    }

    fn switch_off(buffer: &mut BufferState) {
        buffer.markdown = false;
        buffer.document_mut().stop_fence_edit_log();
    }

    #[test]
    fn installed_prepared_text_drops_the_log_markdown_was_switched_off_for() {
        let _metrics = crate::app::capacity_metrics::markdown_work_guard();
        let mut buffer = logging_buffer();
        let paste = "x".repeat(crate::app::domain::buffer::BULK_TEXT_BYTES);
        assert!(buffer.queue_text_preparation(
            vec![(0..0, paste)],
            CursorRange::default(),
            None,
            PieceSource::Paste,
            None,
        ));
        let prepared = buffer.take_text_preparation().unwrap().prepare().unwrap();
        assert!(prepared.document.has_fence_edit_log());
        switch_off(&mut buffer);
        assert!(buffer.install_prepared_text(prepared).is_ok());
        assert!(!buffer.document().has_fence_edit_log());
    }

    #[test]
    fn installed_prepared_text_keeps_the_log_while_markdown_is_on() {
        let _metrics = crate::app::capacity_metrics::markdown_work_guard();
        let mut buffer = logging_buffer();
        assert!(buffer.queue_text_preparation(
            vec![(0..0, "pasted\n".into())],
            CursorRange::default(),
            None,
            PieceSource::Paste,
            None,
        ));
        let prepared = buffer.take_text_preparation().unwrap().prepare().unwrap();
        assert!(buffer.install_prepared_text(prepared).is_ok());
        assert!(buffer.document().has_fence_edit_log());
    }

    #[test]
    fn a_prepared_reload_drops_the_log_markdown_was_switched_off_for() {
        let _metrics = crate::app::capacity_metrics::markdown_work_guard();
        let mut buffer = logging_buffer();
        let mut base = buffer.clone();
        base.prepared_history_base = Some(buffer.document().history_token());
        let loaded = BufferState::new("a.md".into(), "reloaded\n".into(), None);
        let prepared = base
            .prepare_loaded_replacement(loaded, Some(PieceSource::External))
            .unwrap();
        assert!(prepared.document().has_fence_edit_log());
        switch_off(&mut buffer);
        assert!(buffer.replace_from_loaded_buffer_source(prepared, PieceSource::External));
        assert_eq!(buffer.text(), "reloaded\n");
        assert!(!buffer.document().has_fence_edit_log());
    }

    #[test]
    fn a_recovered_result_has_no_log() {
        let mut document = TextDocument::new("recovered".into());
        document.start_fence_edit_log();
        let mut format = BufferState::new("a".into(), String::new(), None).format;
        let metadata = buffer_text_metadata("recovered", &mut format);
        let buffer = BufferState::with_document_text_metadata_refresh_state(
            "Recovered prepared text".into(),
            document,
            None,
            format,
            metadata,
            false,
        );
        assert!(!buffer.markdown);
        assert!(!buffer.document().has_fence_edit_log());
    }
}
