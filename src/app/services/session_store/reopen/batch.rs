//! The stored document of each file that one batch opens.
//!
//! Asking the store once per path read every stored path each time and looked
//! at the files behind them, on the database thread. A batch reads the list of
//! stored paths once and does the looking itself, on the threads that load its
//! files, so a save waits for short reads only.
//!
//! The list ages while the batch loads. A document found in it is taken only
//! if it still has that path, and is otherwise looked for again in a new list.
//! A document closed after the list was read is not found: its file is opened
//! from disk, and the next save keeps the document as a recovered copy.
use super::{ClaimedFiles, stored_files::StoredFiles};
use crate::app::path_identity::alias_index::ObservedPath;
use crate::app::services::chunk_store::ImportContext;
use crate::app::services::session_store::{
    ColdSessionTab, Restorer, SessionStore, database::StoredPath, model::SessionTab,
};
use crate::app::{CanonicalPathKey, domain::WorkspaceTab};
use futures_lite::future::block_on;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// The tab of one path as a shell, with the content it is loaded from later.
type ColdTab = io::Result<Option<(WorkspaceTab, ColdSessionTab)>>;

/// Tabs read by one call of the database worker. A save waits for no more.
const TABS_PER_CALL: usize = 32;

/// One batch of opened paths: the store that may hold their documents, and the
/// files that were open when the batch was asked for.
pub(crate) struct ReopenBatch {
    store: SessionStore,
    claimed: ClaimedFiles<'static>,
    /// A lone path is asked for by its key before the whole list is read.
    lone: bool,
    stored: Mutex<Option<Arc<StoredFiles>>>,
}

impl ReopenBatch {
    pub(crate) fn new(store: SessionStore, claimed: Vec<CanonicalPathKey>, paths: usize) -> Self {
        Self {
            store,
            claimed: ClaimedFiles::new(claimed),
            lone: paths == 1,
            stored: Mutex::default(),
        }
    }

    pub(crate) fn store(&self) -> &SessionStore {
        &self.store
    }

    /// The document stored for `path` with its history, reconciled with the
    /// file; none when the store holds none.
    pub(crate) fn reopen(
        &self,
        path: &Path,
        context: &ImportContext,
    ) -> io::Result<Option<WorkspaceTab>> {
        let path = ObservedPath::new(path);
        let Some(tab) = self.stored_tab(&path)? else {
            return Ok(None);
        };
        let mut tab = super::restore_reopened_with_context(tab, &self.claimed, context)?;
        self.store.bind_tab(&mut tab)?;
        Ok(Some(tab))
    }

    fn stored_tab(&self, path: &ObservedPath) -> io::Result<Option<SessionTab>> {
        if self.lone {
            let key = path.key().clone();
            let hinted = self
                .store
                .worker()?
                .call(move |db| block_on(db.load_retained_key(&key)))?;
            if hinted.is_some() {
                return Ok(hinted);
            }
        }
        let shared = self.stored()?;
        let Some(stored) = shared.find(path).cloned() else {
            return Ok(None);
        };
        let load = |stored: StoredPath| {
            self.store
                .worker()?
                .call(move |db| block_on(db.load_retained_at(&stored)))
        };
        if let Some(tab) = load(stored)? {
            return Ok(Some(tab));
        }
        match self.read_stored()?.find(path).cloned() {
            Some(stored) => load(stored),
            None => Ok(None),
        }
    }

    /// The tab of each path as a shell without its text, in the order of
    /// `paths`; none where the store holds no document of the file.
    pub(crate) fn cold_tabs(&self, paths: &[PathBuf]) -> io::Result<Vec<ColdTab>> {
        let shared = self.stored()?;
        let mut tabs: Vec<_> = paths.iter().map(|_| Ok(None)).collect();
        if shared.is_empty() {
            return Ok(tabs);
        }
        let mut pending: Vec<_> = paths
            .iter()
            .enumerate()
            .filter_map(|(at, path)| Some((at, shared.find(&ObservedPath::new(path))?.clone())))
            .collect();
        let changed = self.read_cold_tabs(&pending, &mut tabs)?;
        if !changed.is_empty() {
            let fresh = self.read_stored()?;
            pending = changed
                .into_iter()
                .filter_map(|at| Some((at, fresh.find(&ObservedPath::new(&paths[at]))?.clone())))
                .collect();
            self.read_cold_tabs(&pending, &mut tabs)?;
        }
        Ok(tabs)
    }

    /// Fills in the tabs of `pending`; the positions of those whose document
    /// has another path now.
    fn read_cold_tabs(
        &self,
        pending: &[(usize, StoredPath)],
        tabs: &mut [ColdTab],
    ) -> io::Result<Vec<usize>> {
        let mut changed = Vec::new();
        for part in pending.chunks(TABS_PER_CALL) {
            let wanted: Vec<_> = part.iter().map(|(_, stored)| stored.clone()).collect();
            let read = self
                .store
                .worker()?
                .call(move |db| Ok(block_on(db.retained_tabs_at(&wanted))))?;
            for (&(at, _), tab) in part.iter().zip(read) {
                if matches!(tab, Ok(None)) {
                    changed.push(at);
                }
                tabs[at] = tab.map(|tab| tab.map(cold_shell));
            }
        }
        Ok(changed)
    }

    fn stored(&self) -> io::Result<Arc<StoredFiles>> {
        let mut stored = self.stored.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(stored) = &*stored {
            return Ok(stored.clone());
        }
        // A failure is not kept: the next path of the batch asks again.
        Ok(stored.insert(self.read_stored()?).clone())
    }

    fn read_stored(&self) -> io::Result<Arc<StoredFiles>> {
        let paths = self
            .store
            .worker()?
            .call(|db| block_on(db.stored_paths()))?;
        Ok(Arc::new(StoredFiles::new(paths)))
    }
}

fn cold_shell(tab: SessionTab) -> (WorkspaceTab, ColdSessionTab) {
    let mut cold = tab.into_parts();
    cold.reopened = true;
    (Restorer::cold_tab_shell(&cold), cold)
}
