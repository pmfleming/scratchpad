//! Reopening restores one retained document tree, then reconciles observed disk text.
use super::{Restorer, SessionStore, model::SessionTab};
use crate::app::CanonicalPathKey;
use crate::app::domain::{BufferState, PieceSource, WorkspaceTab};
use crate::app::services::chunk_store::{ChunkStoreHandle, ImportContext};
use crate::app::services::file_service::{ChosenEncoding, FileService};
use futures_lite::future::block_on;
use std::{
    io,
    path::{Path, PathBuf},
};

mod batch;
#[cfg(test)]
mod batch_tests;
mod claimed_files;
mod stored_files;
#[cfg(test)]
mod tests;
pub(crate) use batch::ReopenBatch;
use claimed_files::ClaimedFiles;
#[cfg(test)]
pub(super) use stored_files::StoredFiles;

pub(crate) enum RetainedTarget {
    Archive(String),
    Document(String),
    Cold(super::ColdSessionTab),
}

pub(super) fn restore_reopened(
    tab: SessionTab,
    claimed: &[CanonicalPathKey],
    store: Option<ChunkStoreHandle>,
) -> io::Result<WorkspaceTab> {
    let context = ImportContext {
        store,
        ..Default::default()
    };
    restore_reopened_with_context(tab, &ClaimedFiles::new(claimed), &context)
}
/// Display preferences a reopened buffer keeps even when its disk text changed:
/// show control characters, right-to-left reading order, settings file.
type Preferences = (bool, bool, bool);

fn restore_reopened_with_context(
    mut tab: SessionTab,
    claimed: &ClaimedFiles<'_>,
    context: &ImportContext,
) -> io::Result<WorkspaceTab> {
    context.check()?;
    let paths: Vec<_> = tab
        .buffers
        .iter_mut()
        .filter_map(|buffer| {
            let preferences = (
                buffer.show_control_chars,
                buffer.right_to_left_reading_order,
                buffer.is_settings_file,
            );
            buffer
                .path
                .take()
                .map(|path| (buffer.id, path, preferences))
        })
        .collect();
    let mut restored = Restorer::restore_tab_with_summary(tab)?.0;
    for (id, path, preferences) in paths {
        let Some(buffer) = restored.buffer_by_id_mut(id) else {
            continue;
        };
        if claimed.has(&path) {
            buffer.recover_as_untitled("recovered");
            continue;
        }
        return_to_file(buffer, path, preferences, context)?;
    }
    Ok(restored)
}

/// Gives a restored buffer its file back, with the text that is on disk now. Without the
/// file the buffer becomes an untitled one, unless there has never been one.
fn return_to_file(
    buffer: &mut BufferState,
    path: PathBuf,
    preferences: Preferences,
    context: &ImportContext,
) -> io::Result<()> {
    let chosen = ChosenEncoding::of(&buffer.format);
    match FileService::observe_decoded_digest_with_context(&path, chosen.as_ref(), context) {
        Ok((state, digest)) => {
            buffer.disk_state = Some(state);
            let digest = reconcile_disk_text(buffer, &path, digest, preferences, context)?;
            buffer.set_path(Some(path));
            buffer.observed_disk_digest = Some(digest);
            buffer.observed_disk_missing = false;
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            buffer.set_path(Some(path));
            if !buffer.awaits_first_save() {
                buffer.recover_as_untitled("recovered");
            }
        }
        Err(error) => {
            return Err(io::Error::new(
                error.kind(),
                format!("Could not reopen {}: {error}", path.display()),
            ));
        }
    }
    Ok(())
}

/// Replaces the restored text with the file's when it changed on disk since it
/// was retained, keeping the retained state as the previous history position.
/// Returns the digest of the text now observed on disk.
fn reconcile_disk_text(
    buffer: &mut BufferState,
    path: &Path,
    digest: String,
    preferences: Preferences,
    context: &ImportContext,
) -> io::Result<String> {
    let baseline = buffer
        .observed_disk_digest
        .as_deref()
        .or(buffer.saved_digest());
    let changed = match baseline {
        Some(baseline) => digest != baseline,
        None => digest != buffer.document().try_content_digest()?,
    };
    if !changed {
        return Ok(digest);
    }
    let chosen = ChosenEncoding::of(&buffer.format);
    let observed = FileService::read_observed_file_with_context(path, chosen.as_ref(), context)?;
    let digest = observed.digest.clone();
    let original_document = Box::new(buffer.document().clone());
    let previous = buffer.document().history_now();
    let loaded = FileService::buffer_from_observed(path, observed);
    if !buffer.replace_from_loaded_buffer_source(loaded, PieceSource::External) {
        return Err(io::Error::other("Reopened text is unreadable"));
    }
    if buffer.document().history_now() != previous {
        buffer.pending_reopen_external = Some(buffer.document().history_now());
        buffer.pending_reopen_original = Some(original_document);
    }
    (
        buffer.show_control_chars,
        buffer.right_to_left_reading_order,
        buffer.is_settings_file,
    ) = preferences;
    Ok(digest)
}

impl SessionStore {
    pub(crate) fn reopen_target(
        &self,
        target: RetainedTarget,
        claimed: &[CanonicalPathKey],
    ) -> io::Result<WorkspaceTab> {
        match target {
            RetainedTarget::Cold(tab) => self.restore_cold_session_tab(tab).map(|r| r.0),
            RetainedTarget::Archive(token) => self.reopen_archive_with_claimed(&token, claimed),
            RetainedTarget::Document(id) => {
                let tab = self
                    .worker()?
                    .call(move |db| block_on(db.load_retained_document(&id)))?;
                self.restore_reopened_bound(tab, claimed)
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn reopen_archive(&self, token: &str) -> io::Result<WorkspaceTab> {
        self.reopen_archive_with_claimed(token, &[])
    }

    pub(crate) fn reopen_archive_with_claimed(
        &self,
        token: &str,
        claimed: &[CanonicalPathKey],
    ) -> io::Result<WorkspaceTab> {
        let token = token.to_owned();
        let tab = self
            .worker()?
            .call(move |db| block_on(db.read_closed_tab(&token)))?;
        self.restore_reopened_bound(tab, claimed)
    }
    fn restore_reopened_bound(
        &self,
        tab: SessionTab,
        claimed: &[CanonicalPathKey],
    ) -> io::Result<WorkspaceTab> {
        let mut tab = restore_reopened(tab, claimed, self.opened_chunk_store())?;
        self.bind_tab(&mut tab)?;
        Ok(tab)
    }

    /// The one path as a batch of its own.
    #[cfg(test)]
    pub(crate) fn cold_tab_for_path(
        &self,
        path: &Path,
    ) -> io::Result<Option<(WorkspaceTab, super::ColdSessionTab)>> {
        ReopenBatch::new(self.clone(), Vec::new(), 1)
            .cold_tabs(&[path.to_owned()])?
            .remove(0)
    }

    #[cfg(test)]
    pub(crate) fn reopen_path_with_claimed(
        &self,
        path: &Path,
        claimed: &[CanonicalPathKey],
    ) -> io::Result<Option<WorkspaceTab>> {
        let context = ImportContext {
            store: self.opened_chunk_store(),
            ..Default::default()
        };
        ReopenBatch::new(self.clone(), claimed.to_vec(), 1).reopen(path, &context)
    }
}
