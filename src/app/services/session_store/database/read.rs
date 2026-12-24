use super::{
    Database, StoredSession, error, invalid,
    quarantine::{damaged, damaged_id},
};
use crate::app::services::session_store::{
    model::{SessionManifest, SessionTab},
    validation,
};
use std::collections::HashSet;
use std::io;
use std::time::Instant;

fn validate_required(tabs: &[SessionTab], contains: impl Fn(&str) -> bool) -> io::Result<()> {
    if let Some(buffer) = tabs
        .iter()
        .flat_map(|tab| &tab.buffers)
        .find(|buffer| !contains(&buffer.temp_id))
    {
        return Err(damaged(
            &buffer.temp_id,
            "required recovery content is missing",
        ));
    }
    Ok(())
}
/// The tab set must hold the expected number of tabs, and no document may
/// appear in two of them.
fn validate_tab_set(manifest: &SessionManifest, active_only: bool) -> io::Result<()> {
    let expected = if active_only {
        manifest.tab_count.min(1)
    } else {
        manifest.tab_count
    };
    if manifest.tabs.len() != expected {
        return Err(invalid("missing saved tabs"));
    }
    let mut ids = HashSet::new();
    let mut buffers = manifest.tabs.iter().flat_map(|t| &t.buffers);
    if buffers.any(|b| !ids.insert(&b.temp_id)) {
        return Err(invalid("same document appears in more than one tab"));
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(in crate::app::services::session_store) enum ReadScope {
    All,
    Active,
    Shells,
}

impl Database {
    pub(crate) async fn load(&mut self, scope: ReadScope) -> io::Result<Option<StoredSession>> {
        self.ensure_healthy()?;
        let store = self.chunk_store()?;
        store.epoch().ensure_open()?;
        store.set_bulk_stopped(false);
        let result = self
            .read_session(scope)
            .await
            .map_err(|cause| self.quarantine_error(cause));
        if let Err(error) = &result {
            if damaged_id(error).is_none() {
                self.block_unless_passing(error);
            }
        } else if !matches!(scope, ReadScope::Active) {
            self.verified = true;
        }
        result
    }
    async fn read_session(&mut self, scope: ReadScope) -> io::Result<Option<StoredSession>> {
        let mut profile = super::super::SessionRestoreProfile::default();
        let phase = Instant::now();
        self.validate_session_root(scope).await?;
        profile.orphan_validation_ns = phase.elapsed().as_nanos();
        let phase = Instant::now();
        let Some(mut manifest) = self.read_manifest().await? else {
            return Ok(None);
        };
        self.read_tabs(&mut manifest, scope).await?;
        profile.layout_read_ns = phase.elapsed().as_nanos();
        self.reject_protected_tabs(&manifest, scope)?;
        self.read_contents_repairing(&mut manifest, scope, &mut profile)
            .await?;
        if matches!(scope, ReadScope::Active) {
            manifest.active_tab_index = 0;
        }
        Ok(Some(StoredSession {
            manifest,
            quarantined: self.quarantined.keys().cloned().collect(),
            profile,
        }))
    }
    /// A full read refuses any protected document; no read accepts text
    /// manifests without a document.
    async fn validate_session_root(&self, scope: ReadScope) -> io::Result<()> {
        if matches!(scope, ReadScope::All)
            && let Some(id) = self.quarantined.keys().next()
        {
            return Err(damaged(id, "original recovery data is protected"));
        }
        if self.integer("SELECT (SELECT count(*) FROM document_text t LEFT JOIN documents d ON t.temp_id=d.id WHERE d.id IS NULL)+(SELECT count(*) FROM document_tail t LEFT JOIN documents d ON t.temp_id=d.id WHERE d.id IS NULL)+(SELECT count(*) FROM document_pieces t LEFT JOIN documents d ON t.id=d.id WHERE d.id IS NULL)").await?!=0 {return Err(invalid("unmatched saved text"));}
        Ok(())
    }
    /// Reads that load text refuse a tab holding a protected document.
    fn reject_protected_tabs(
        &self,
        manifest: &SessionManifest,
        scope: ReadScope,
    ) -> io::Result<()> {
        if !matches!(scope, ReadScope::Shells)
            && let Some(buffer) = manifest
                .tabs
                .iter()
                .flat_map(|t| &t.buffers)
                .find(|b| self.quarantined.contains_key(&b.temp_id))
        {
            return Err(damaged(
                &buffer.temp_id,
                "original recovery data is protected",
            ));
        }
        Ok(())
    }
    /// Reads the scope's contents, retrying after each repaired length. Other
    /// damage protects the document; a shell read keeps that tab cold instead
    /// of failing.
    async fn read_contents_repairing(
        &mut self,
        manifest: &mut SessionManifest,
        scope: ReadScope,
        profile: &mut super::super::SessionRestoreProfile,
    ) -> io::Result<()> {
        loop {
            let Err(cause) = self.read_contents(manifest, scope, profile).await else {
                return Ok(());
            };
            if self.repair_length_error(&cause).await? {
                continue;
            }
            self.protect_damaged(&cause, &manifest.tabs).await?;
            if !matches!(scope, ReadScope::Shells) || damaged_id(&cause).is_none() {
                return Err(cause);
            }
            // Keep a failed active tab cold, with its original recovery payload.
            return Ok(());
        }
    }
    /// Validates the scope's text and reads its histories. Shell reads load
    /// history only for the active tab.
    async fn read_contents(
        &mut self,
        manifest: &mut SessionManifest,
        scope: ReadScope,
        profile: &mut super::super::SessionRestoreProfile,
    ) -> io::Result<()> {
        let phase = Instant::now();
        self.validate_contents(manifest, scope).await?;
        profile.content_validation_ns = phase.elapsed().as_nanos();
        let phase = Instant::now();
        let tabs = if matches!(scope, ReadScope::Shells) {
            let active = manifest.active_tab_index;
            manifest
                .tabs
                .get_mut(active)
                .map_or_default(std::slice::from_mut)
        } else {
            &mut manifest.tabs
        };
        self.read_histories(tabs).await?;
        profile.history_read_ns = phase.elapsed().as_nanos();
        Ok(())
    }
    async fn validate_contents(
        &mut self,
        manifest: &SessionManifest,
        scope: ReadScope,
    ) -> io::Result<()> {
        match scope {
            ReadScope::All => {
                // Protecting a damaged document writes no text, so the ids still
                // hold, and a full read refuses it all the same.
                let stored = self.validate_document_pieces(&manifest.tabs).await?;
                validate_required(&manifest.tabs, |id| stored.contains(id))?;
            }
            ReadScope::Active => {
                self.validate_tab_text(&manifest.tabs).await?;
            }
            ReadScope::Shells => {
                self.validate_document_pieces(&manifest.tabs).await?;
                self.validate_tab_text(
                    manifest
                        .tabs
                        .get(manifest.active_tab_index)
                        .map_or_default(std::slice::from_ref),
                )
                .await?;
            }
        }
        Ok(())
    }
    async fn read_manifest(&self) -> io::Result<Option<SessionManifest>> {
        let states = self
            .query_collect(
                "SELECT tab_count,active_tab_index,active_surface FROM session_state WHERE id=1",
                (),
                |r| {
                    Ok(super::layouts::StateRow {
                        tab_count: usize::try_from(r.get::<i64>(0).map_err(error)?)
                            .map_err(invalid)?,
                        active_tab_index: usize::try_from(r.get::<i64>(1).map_err(error)?)
                            .map_err(invalid)?,
                        active_surface: r.get(2).map_err(error)?,
                    })
                },
            )
            .await?;
        let Some(state) = states.into_iter().next() else {
            if self.integer("SELECT (SELECT count(*) FROM tabs)+(SELECT count(*) FROM document_pieces)+(SELECT count(*) FROM document_text)+(SELECT count(*) FROM document_tail)+(SELECT count(*) FROM history)+(SELECT count(*) FROM documents)+(SELECT count(*) FROM quarantine)+(SELECT count(*) FROM closed_tabs)+(SELECT count(*) FROM layouts)+(SELECT count(*) FROM layout_documents)+(SELECT count(*) FROM layout_views)+(SELECT count(*) FROM document_history)+(SELECT count(*) FROM activity)").await? != 0 { return Err(invalid("session save record missing")); }
            return Ok(None);
        };
        if state.active_tab_index >= state.tab_count.max(1) {
            return Err(invalid("invalid active tab"));
        }
        Ok(Some(SessionManifest {
            version: super::super::SESSION_VERSION,
            tab_count: state.tab_count,
            active_tab_index: state.active_tab_index,
            active_surface: super::document_rows::parse_enum(state.active_surface)?,
            tabs: Vec::new(),
        }))
    }
    async fn read_tabs(&self, manifest: &mut SessionManifest, scope: ReadScope) -> io::Result<()> {
        if self
            .integer("SELECT count(*) FROM tabs t JOIN closed_tabs c ON t.layout_id=c.layout_id")
            .await?
            != 0
        {
            return Err(invalid("two tabs share a layout"));
        }
        let active_only = matches!(scope, ReadScope::Active);
        let rows = self
            .read_tab_positions(active_only, manifest.active_tab_index)
            .await?;
        let ids: Vec<_> = rows.iter().map(|r| r.1).collect();
        let mut layouts = self.read_layouts(&ids).await?;
        let first = if active_only {
            manifest.active_tab_index
        } else {
            0
        };
        for (offset, (position, id)) in rows.into_iter().enumerate() {
            if position != first + offset {
                return Err(invalid("saved tab order has gaps"));
            }
            manifest.tabs.push(
                layouts
                    .remove(&id)
                    .ok_or_else(|| invalid("saved tab layout missing"))?,
            );
        }
        validate_tab_set(manifest, active_only)
    }
    /// `(position, layout_id)` of every tab, or of the active tab only.
    async fn read_tab_positions(
        &self,
        active_only: bool,
        active_tab_index: usize,
    ) -> io::Result<Vec<(usize, u64)>> {
        self.query_collect(
            "SELECT position,layout_id FROM tabs WHERE ?1=0 OR position=?2 ORDER BY position",
            turso::params![
                i64::from(active_only),
                i64::try_from(active_tab_index).map_err(invalid)?
            ],
            |r| {
                Ok((
                    usize::try_from(r.get::<i64>(0).map_err(error)?).map_err(invalid)?,
                    super::document_rows::unsigned(r.get(1).map_err(error)?)?,
                ))
            },
        )
        .await
    }

    pub(crate) async fn hydrate(&mut self, mut tab: SessionTab) -> io::Result<SessionTab> {
        self.ensure_healthy()?;
        let result = loop {
            let Err(cause) = self.read_hydrated(&mut tab).await else {
                break Ok(());
            };
            if self.repair_length_error(&cause).await? {
                continue;
            }
            let protected = self.protect_current_buffer(&cause).await;
            if matches!(&protected, Ok(false)) {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "tab closed before its text loaded",
                ));
            }
            if let Err(cause) = &protected {
                self.blocked = Some(cause.to_string());
            }
            break protected.and(Err(cause));
        };
        if let Err(error) = &result
            && damaged_id(error).is_none()
        {
            self.block_unless_passing(error);
        }
        result.map_err(|cause| self.quarantine_error(cause))?;
        Ok(tab)
    }
    // Jobs can outlive a tab or carry older metadata. Archive the committed
    // metadata, not the queued payload; false means no current buffer reference.
    pub(super) async fn protect_current_buffer(&mut self, cause: &io::Error) -> io::Result<bool> {
        let Some(id) = damaged_id(cause) else {
            return Ok(true);
        };
        if self.quarantined.contains_key(id) {
            return Ok(true);
        }
        let Some(mut manifest) = self.read_manifest().await? else {
            return Ok(false);
        };
        self.read_tabs(&mut manifest, ReadScope::All).await?;
        if !manifest
            .tabs
            .iter()
            .flat_map(|tab| &tab.buffers)
            .any(|buffer| buffer.temp_id == id)
        {
            return Ok(false);
        }
        self.protect_damaged(cause, &manifest.tabs).await?;
        Ok(true)
    }
    async fn read_hydrated(&self, tab: &mut SessionTab) -> io::Result<()> {
        validation::validate_tab(tab)?;
        self.validate_tab_text(std::slice::from_ref(tab)).await?;
        self.read_histories(std::slice::from_mut(tab)).await
    }
    /// Protects every document of `tabs` without text; the ids of all documents
    /// that have one.
    async fn validate_document_pieces(
        &mut self,
        tabs: &[SessionTab],
    ) -> io::Result<HashSet<String>> {
        let ids = self
            .string_set("SELECT id FROM document_pieces WHERE part=0")
            .await?;
        for buffer in tabs
            .iter()
            .flat_map(|tab| &tab.buffers)
            .filter(|buffer| !ids.contains(&buffer.temp_id))
        {
            self.protect_damaged(
                &damaged(&buffer.temp_id, "required recovery content is missing"),
                tabs,
            )
            .await?;
        }
        Ok(ids)
    }
}
