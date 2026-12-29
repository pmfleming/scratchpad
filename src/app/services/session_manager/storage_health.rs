use super::{ScratchpadApp, StatusDomain};
use crate::app::app_state::StatusSeverity;
use crate::app::domain::buffer::SnapshotRevision;
use crate::app::domain::{BufferState, TabManager, WorkspaceTab};
use crate::app::services::chunk_store::{ChunkStoreHandle, Health};
use crate::app::services::session_store::CapturedClosedTab;
use eframe::egui::{Event, ImeEvent};

const HEALTHY: u8 = 0;
const UNAVAILABLE: u8 = 2;
const REFUSED: u8 = 3;

/// The buffer (id and revision) a refusal was raised for, and the message shown.
type Refusal = (Option<(u64, SnapshotRevision)>, String);

#[derive(Default)]
pub(crate) struct StorageStatus {
    /// Last announced `(health kind, pressure)`.
    last: (u8, u8),
    last_fault: u64,
    refusal: Option<Refusal>,
    new_refusal: bool,
    pub(crate) warning: Option<StorageWarning>,
}
pub(crate) struct StorageWarning {
    pub(crate) message: String,
    pub(crate) detail: String,
    pub(crate) red: bool,
    pub(crate) unavailable: bool,
}

fn health_kind(health: &Health) -> u8 {
    match health {
        Health::Healthy => HEALTHY,
        Health::Failing(_) => 1,
        Health::Unavailable(_) => UNAVAILABLE,
    }
}

pub(crate) fn poll_storage_health(app: &mut ScratchpadApp) {
    let health = app.state.persistence.session_store.storage_health();
    let kind = health_kind(&health);
    let previous = app.state.persistence.storage.last;
    let failure_ram = app.state.app_settings.history.failure_ram.bytes as usize;
    let store = app.state.persistence.session_store.opened_chunk_store();
    if let Some(store) = &store {
        store.set_failure_limit(failure_ram);
    }
    if kind == HEALTHY && previous.0 == HEALTHY {
        refresh_read_fault_attention(app, store.as_ref());
        warn_of_failed_restore(app);
        return;
    }
    let tails = count_ram_and_attention(app, store.as_ref(), kind, previous.0);
    let (used, limit) = store.as_ref().map_or((tails, failure_ram), |store| {
        store.reap_abandoned();
        store.set_other_ram_bytes(tails);
        (store.ram_only_bytes(), store.failure_limit())
    });
    let refusal = app.state.persistence.storage.refusal.as_ref();
    let pressure = pressure_level(refusal.is_some(), used, limit);
    let warning = storage_warning(&health, refusal, pressure, used, limit);
    let key = (kind, pressure);
    if kind == HEALTHY {
        app.state.persistence.storage.refusal = None;
        if !app.state.persistence.session_restore_failed {
            app.state
                .status
                .set_info_status_in_domain(StatusDomain::Session, "Session saving has resumed");
        }
    } else if key != previous
        && let Some(warning) = &warning
    {
        app.state.status.set_status_with_detail(
            StatusSeverity::Warning,
            StatusDomain::Session,
            warning.message.clone(),
            warning.detail.clone(),
        );
    }
    app.state.persistence.storage.last = key;
    app.state.persistence.storage.warning = warning;
}

/// Keeps a warning up while nothing is saved because the previous session was
/// not restored. The store itself can be healthy then, as when the disk was
/// full only for a while.
fn warn_of_failed_restore(app: &mut ScratchpadApp) {
    let persistence = &mut app.state.persistence;
    if !persistence.session_restore_failed {
        persistence.storage.warning = None;
    } else if persistence.storage.warning.is_none() {
        persistence.storage.warning = Some(StorageWarning {
            message: "Session not saving. The previous one was not restored.".to_owned(),
            detail: "The previous session is kept as it is. Restart Scratchpad to try to restore it again, or start a new session.\nUntil then, text that is not saved to a file will be lost on exit.".to_owned(),
            red: false,
            unavailable: true,
        });
    }
}

/// While storage stays healthy, only buffers with read faults need attention:
/// every tab after a new fault epoch, otherwise just the active tab. Healthy
/// stores do not scan every tab or count evictable text on each frame.
fn refresh_read_fault_attention(app: &mut ScratchpadApp, store: Option<&ChunkStoreHandle>) {
    let fault = store.map_or(0, ChunkStoreHandle::fault_epoch);
    if fault != app.state.persistence.storage.last_fault {
        app.state.persistence.storage.last_fault = fault;
        let buffers = app.tab_manager.tabs.as_mut_slice().iter_mut();
        clear_read_fault_attention(buffers.flat_map(|tab| tab.buffers_mut()));
    }
    if let Some(tab) = app.tab_manager.active_tab_mut() {
        clear_read_fault_attention(tab.buffers_mut());
    }
}

fn clear_read_fault_attention<'a>(buffers: impl Iterator<Item = &'a mut BufferState>) {
    for buffer in buffers {
        if buffer.document().piece_tree().read_fault().is_some() {
            buffer.update_storage_attention(false);
        }
    }
}

/// 0 = comfortable, 1 = at least 80% of the limit, 2 = at the limit, 3 = a refusal is shown.
fn pressure_level(refused: bool, used: usize, limit: usize) -> u8 {
    if refused {
        REFUSED
    } else if used >= limit {
        2
    } else {
        u8::from(used >= limit.saturating_mul(4) / 5)
    }
}

fn storage_warning(
    health: &Health,
    refusal: Option<&Refusal>,
    pressure: u8,
    used: usize,
    limit: usize,
) -> Option<StorageWarning> {
    let (Health::Failing(cause) | Health::Unavailable(cause)) = health else {
        return None;
    };
    let message = refusal.map_or_else(
        || match pressure {
            2 => "Session not saving. Memory limit reached.".to_owned(),
            1 => "Session not saving. Memory nearly full.".to_owned(),
            _ => "Session not saving. Text is in memory only.".to_owned(),
        },
        |(_, cause)| cause.clone(),
    );
    Some(StorageWarning {
        message,
        red: pressure >= 2,
        unavailable: health_kind(health) == UNAVAILABLE,
        detail: format!(
            "{cause}\nRAM-only text: {used} bytes; limit: {limit} bytes.\nText held only in memory will be lost on a crash or exit unless saved to a file. Large pastes and file opens are refused at the limit. Save to files, free disk space, or raise the limit in Settings."
        ),
    })
}

/// Binds every buffer to the store, refreshes its storage attention, collects
/// new refusals and returns the RAM-only bytes held outside the chunk store.
fn count_ram_and_attention(
    app: &mut ScratchpadApp,
    store: Option<&ChunkStoreHandle>,
    kind: u8,
    previous: u8,
) -> usize {
    let persistence = &mut app.state.persistence;
    let mut tails = persistence
        .pending_closed_tabs
        .iter()
        .map(CapturedClosedTab::ram_tail_bytes)
        .sum::<usize>();
    let mut new_refusal = std::mem::take(&mut persistence.storage.new_refusal);
    for tab in app.tab_manager.tabs.as_mut_slice() {
        let refusal = &mut persistence.storage.refusal;
        let (bytes, refused) = count_tab(tab, store, kind != HEALTHY, refusal);
        tails = tails.saturating_add(bytes);
        new_refusal |= refused;
    }
    let tabs = &app.tab_manager;
    let refusal = &mut persistence.storage.refusal;
    if refusal.as_ref().is_some_and(|(owner, _)| {
        !refusal_owner_unchanged(tabs, owner.as_ref())
            || kind == HEALTHY
            || (kind != previous && !new_refusal)
    }) {
        *refusal = None;
    }
    tails
}

/// One tab's share of [`count_ram_and_attention`]: its RAM-only bytes,
/// including deferred editor input, and whether a buffer raised a refusal
/// (the last one raised is kept in `refusal`).
fn count_tab(
    tab: &mut WorkspaceTab,
    store: Option<&ChunkStoreHandle>,
    attention: bool,
    refusal: &mut Option<Refusal>,
) -> (usize, bool) {
    let (mut tails, mut refused) = (0usize, false);
    for buffer in tab.buffers_mut() {
        if let Some(store) = store {
            let _ = buffer.document_mut().bind_store(store.clone());
        }
        tails = tails.saturating_add(buffer.document().piece_tree().ram_tail_bytes());
        if let Some(cause) = buffer.storage_refusal.take() {
            refused = true;
            *refusal = Some((Some((buffer.id, buffer.storage_revision())), cause.into()));
        }
        buffer.update_storage_attention(attention);
    }
    for view in tab.layout.views() {
        let deferred = view.deferred_editor_events.iter().map(deferred_text_bytes);
        tails = tails.saturating_add(deferred.sum());
    }
    (tails, refused)
}

fn deferred_text_bytes(event: &Event) -> usize {
    match event {
        Event::Text(text) | Event::Paste(text) | Event::Ime(ImeEvent::Commit(text)) => text.len(),
        _ => 0,
    }
}

/// A refusal stays relevant while its buffer is unchanged (or, for an
/// ownerless refusal, while no tabs are open).
fn refusal_owner_unchanged(tabs: &TabManager, owner: Option<&(u64, SnapshotRevision)>) -> bool {
    owner.map_or_else(
        || tabs.tabs.is_empty(),
        |(id, revision)| {
            tabs.buffer_by_id(*id)
                .is_some_and(|buffer| buffer.storage_revision() == *revision)
        },
    )
}

pub(crate) fn note_file_refusal(app: &mut ScratchpadApp, path: &std::path::Path, cause: &str) {
    if app.state.persistence.session_store.storage_health() == Health::Healthy
        || !(cause.contains("limit") || cause.contains("memory"))
    {
        return;
    }
    let owner = app.tab_manager.active_tab().map(|tab| {
        let buffer = tab.active_buffer();
        (buffer.id, buffer.storage_revision())
    });
    app.state.persistence.storage.refusal = Some((
        owner,
        format!("Could not open {}. Memory limit reached.", path.display()),
    ));
    app.state.persistence.storage.new_refusal = true;
}

#[cfg(test)]
mod tests {
    use super::{
        HEALTHY, REFUSED, UNAVAILABLE, deferred_text_bytes, health_kind, pressure_level,
        refusal_owner_unchanged, storage_warning,
    };
    use crate::app::domain::{BufferState, TabManager, WorkspaceTab};
    use crate::app::services::chunk_store::Health;
    use eframe::egui::{Event, ImeEvent};

    #[test]
    fn pressure_grades_refusals_limits_and_the_warning_threshold() {
        for (refused, used, limit, expected) in [
            (true, 0, 100, REFUSED),
            (false, 100, 100, 2),
            (false, 80, 100, 1),
            (false, 79, 100, 0),
            (false, 0, 0, 2),
        ] {
            assert_eq!(
                pressure_level(refused, used, limit),
                expected,
                "{used}/{limit}"
            );
        }
    }

    #[test]
    fn warnings_describe_failing_and_unavailable_storage_only() {
        assert!(storage_warning(&Health::Healthy, None, 2, 1, 2).is_none());
        let failing = Health::Failing("disk full".into());
        for (pressure, message, red) in [
            (0, "Session not saving. Text is in memory only.", false),
            (1, "Session not saving. Memory nearly full.", false),
            (2, "Session not saving. Memory limit reached.", true),
        ] {
            let warning = storage_warning(&failing, None, pressure, 5, 10).unwrap();
            assert_eq!(warning.message, message);
            assert_eq!(warning.red, red);
            assert!(!warning.unavailable);
            assert!(
                warning
                    .detail
                    .starts_with("disk full\nRAM-only text: 5 bytes; limit: 10 bytes.")
            );
        }
        let refusal = (
            None,
            "Could not open big.txt. Memory limit reached.".to_owned(),
        );
        let unavailable = Health::Unavailable("writer stopped".into());
        let warning = storage_warning(&unavailable, Some(&refusal), REFUSED, 0, 1).unwrap();
        assert_eq!(warning.message, refusal.1);
        assert!(warning.red && warning.unavailable);
        assert_eq!(
            [Health::Healthy, failing, unavailable].map(|health| health_kind(&health)),
            [HEALTHY, 1, UNAVAILABLE]
        );
    }

    #[test]
    fn only_deferred_text_input_counts_as_ram_bytes() {
        for (event, bytes) in [
            (Event::Text("λx".into()), 3),
            (Event::Paste("paste".into()), 5),
            (Event::Ime(ImeEvent::Commit("ime".into())), 3),
            (Event::Copy, 0),
        ] {
            assert_eq!(deferred_text_bytes(&event), bytes, "{event:?}");
        }
    }

    #[test]
    fn refusals_stay_only_while_their_buffer_is_unchanged() {
        assert!(refusal_owner_unchanged(
            &TabManager::for_test_tabs(Vec::new()),
            None
        ));
        let note = BufferState::new("note".into(), "text".into(), None);
        let mut tabs = TabManager::for_test_tabs(vec![WorkspaceTab::new(note)]);
        assert!(!refusal_owner_unchanged(&tabs, None));
        let buffer = tabs.tabs[0].active_buffer();
        let owner = (buffer.id, buffer.storage_revision());
        assert!(refusal_owner_unchanged(&tabs, Some(&owner)));
        assert!(!refusal_owner_unchanged(
            &tabs,
            Some(&(owner.0 + 1, owner.1.clone()))
        ));
        tabs.tabs[0]
            .active_buffer_mut()
            .replace_text("edited".into());
        assert!(!refusal_owner_unchanged(&tabs, Some(&owner)));
    }
}
