//! Durable observations; none carries an editor state or node target.
use crate::app::{app_state::ScratchpadApp, domain::BufferState};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ActivityKind {
    Created,
    Opened,
    Closed,
    DiskConflict,
    Missing,
    ReplaceAll {
        operation_id: u64,
        files: usize,
        matches: usize,
    },
}

impl ActivityKind {
    /// The persisted key and the UI label of each kind. A key must stay the
    /// kind's serde name: `from_storage` reads it back through serde.
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Created => ("created", "Created"),
            Self::Opened => ("opened", "Opened"),
            Self::Closed => ("closed", "Closed"),
            Self::DiskConflict => ("disk_conflict", "Changed on disk — local work kept"),
            Self::Missing => ("missing", "File missing on disk"),
            Self::ReplaceAll { .. } => ("replace_all", "Replace all"),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ActivityEvent {
    pub(crate) sequence: u64,
    pub(crate) timestamp: u64,
    pub(crate) kind: ActivityKind,
    pub(crate) document: String,
    pub(crate) name: String,
    pub(crate) path: Option<String>,
}

impl ActivityEvent {
    pub(crate) fn new(kind: ActivityKind, buffer: &BufferState) -> Self {
        Self {
            sequence: crate::app::domain::buffer::next_text_history_global_seq(),
            timestamp: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            kind,
            document: buffer.temp_id.clone(),
            name: buffer.name.clone(),
            path: buffer
                .path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
        }
    }
}

pub(crate) fn record_installed(app: &mut ScratchpadApp, documents: &[String], kind: ActivityKind) {
    let documents: std::collections::HashSet<_> = documents.iter().map(String::as_str).collect();
    let events: Vec<_> = app
        .tab_manager
        .tabs
        .as_slice()
        .iter()
        .flat_map(|t| t.buffers())
        .filter(|b| !b.is_loading_preview && documents.contains(b.temp_id.as_str()))
        .map(|b| ActivityEvent::new(kind, b))
        .collect();
    if !events.is_empty() {
        app.state.persistence.pending_activity.extend(events);
        if kind == ActivityKind::Opened {
            for buffer in app
                .tab_manager
                .tabs
                .as_mut_slice()
                .iter_mut()
                .flat_map(|tab| tab.buffers_mut())
                .filter(|b| documents.contains(b.temp_id.as_str()))
            {
                buffer.pending_reopen_original = None;
                if let Some(node) = buffer.pending_reopen_external.take() {
                    buffer.document_mut().order_external_edit_after_open(node);
                }
            }
        }
        app.tab_manager.mark_session_dirty();
    }
}

impl ActivityKind {
    pub(crate) fn storage_key(self) -> Result<String, serde_json::Error> {
        match self {
            Self::ReplaceAll { .. } => serde_json::to_string(&self),
            _ => Ok(self.names().0.into()),
        }
    }
    pub(crate) fn from_storage(text: String) -> Result<Self, serde_json::Error> {
        if text.starts_with('{') {
            serde_json::from_str(&text)
        } else {
            serde_json::from_value(serde_json::Value::String(text))
        }
    }
    pub(crate) fn summary(self) -> String {
        match self {
            Self::ReplaceAll { files, matches, .. } => {
                format!("Replace all · {matches} matches in {files} files")
            }
            _ => self.names().1.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ActivityKind;

    #[test]
    fn storage_keys_keep_their_persisted_names_and_read_back() {
        let replace_all = ActivityKind::ReplaceAll {
            operation_id: 7,
            files: 2,
            matches: 3,
        };
        for (kind, key) in [
            (ActivityKind::Created, "created"),
            (ActivityKind::Opened, "opened"),
            (ActivityKind::Closed, "closed"),
            (ActivityKind::DiskConflict, "disk_conflict"),
            (ActivityKind::Missing, "missing"),
            (
                replace_all,
                r#"{"replace_all":{"operation_id":7,"files":2,"matches":3}}"#,
            ),
        ] {
            let stored = kind.storage_key().unwrap();
            assert_eq!(stored, key, "{kind:?}");
            assert_eq!(
                ActivityKind::from_storage(stored).unwrap(),
                kind,
                "{kind:?}"
            );
        }
    }
}
