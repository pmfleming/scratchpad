use super::ScratchpadApp;
use crate::app::domain::BufferId;
use crate::app::services::file_controller::FileController;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A directory is rescanned once it has been quiet for this long.
const FILE_WATCH_DEBOUNCE: Duration = Duration::from_millis(150);
/// One that never is, say because a log is written there, is rescanned this
/// long after the first change.
const LONGEST_DEBOUNCE: Duration = Duration::from_secs(1);

impl ScratchpadApp {
    pub(crate) fn poll_file_watcher(&mut self, ctx: &egui::Context) {
        self.sync_watched_file_directories();
        self.state
            .file_watch
            .collect_file_watch_events(Instant::now());
        self.apply_due_file_watch_rescans();

        if !self.state.file_watch.pending_file_watch_rescans.is_empty() {
            ctx.request_repaint_after(FILE_WATCH_DEBOUNCE);
        }
    }

    fn sync_watched_file_directories(&mut self) {
        let now = Instant::now();
        let generation = self.tab_manager.open_files_generation;
        if !self
            .state
            .file_watch
            .directories
            .needs_refresh(generation, now)
        {
            return;
        }
        let paths = self
            .tab_manager
            .tabs
            .iter()
            .flat_map(|tab| tab.buffers())
            .filter_map(|buffer| buffer.path.as_deref().map(|path| (buffer.id, path)));
        let watch = &mut self.state.file_watch;
        for dir in watch.directories.refresh(generation, now, paths) {
            watch.pending_file_watch_rescans.changed(dir, now);
        }
        let dirs = self
            .state
            .file_watch
            .directories
            .members
            .keys()
            .cloned()
            .collect();
        self.state.file_watch.set_watched_file_directories(dirs);
    }

    fn apply_due_file_watch_rescans(&mut self) {
        let due_dirs = self
            .state
            .file_watch
            .pending_file_watch_rescans
            .take_due(Instant::now());
        if due_dirs.is_empty() {
            return;
        }

        let buffer_ids = self.buffer_ids_in_directories(&due_dirs);
        for buffer_id in buffer_ids {
            FileController::refresh_buffer_disk_state_by_id(self, buffer_id);
        }
    }

    fn buffer_ids_in_directories(&self, dirs: &[PathBuf]) -> Vec<BufferId> {
        let mut ids: Vec<_> = dirs
            .iter()
            .filter_map(|dir| self.state.file_watch.directories.members.get(dir))
            .flatten()
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

// Periodic revalidation handles missing/recreated directories and retargeted
// symlinks without moving filesystem calls back into every logic pass.
const DIRECTORY_REVALIDATE: Duration = Duration::from_secs(5);

/// The directories that changed and wait to be rescanned.
#[derive(Default)]
pub(super) struct PendingRescans(HashMap<PathBuf, PendingRescan>);

struct PendingRescan {
    due_at: Instant,
    due_by: Instant,
}

impl PendingRescans {
    pub(super) fn changed(&mut self, dir: PathBuf, now: Instant) {
        let rescan = self.0.entry(dir).or_insert_with(|| PendingRescan {
            due_at: now,
            due_by: now + LONGEST_DEBOUNCE,
        });
        rescan.due_at = rescan.due_by.min(now + FILE_WATCH_DEBOUNCE);
    }

    fn take_due(&mut self, now: Instant) -> Vec<PathBuf> {
        let due = self.0.extract_if(|_, rescan| rescan.due_at <= now);
        due.map(|(dir, _)| dir).collect()
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Default)]
pub(super) struct WatchDirectories {
    generation: Option<u64>,
    refresh_at: Option<Instant>,
    members: HashMap<PathBuf, Vec<BufferId>>,
}

impl WatchDirectories {
    pub(super) fn invalidate(&mut self) {
        self.generation = None;
    }

    fn needs_refresh(&self, generation: u64, now: Instant) -> bool {
        self.generation != Some(generation) || self.refresh_at.is_some_and(|at| now >= at)
    }

    /// Returns the directories that files known before are in now instead of
    /// another one: what happened there until it is watched is not known.
    fn refresh<'a>(
        &mut self,
        generation: u64,
        now: Instant,
        paths: impl Iterator<Item = (BufferId, &'a Path)>,
    ) -> Vec<PathBuf> {
        let mut parents: HashMap<&Path, Vec<BufferId>> = HashMap::new();
        for (id, path) in paths {
            if let Some(parent) = path.parent() {
                parents.entry(parent).or_default().push(id);
            }
        }
        let before = std::mem::take(&mut self.members);
        for (parent, ids) in parents {
            let normalized = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
            self.members.entry(normalized).or_default().extend(ids);
        }
        self.generation = Some(generation);
        self.refresh_at = (!self.members.is_empty()).then_some(now + DIRECTORY_REVALIDATE);
        self.taken_over_from(&before)
    }

    fn taken_over_from(&self, before: &HashMap<PathBuf, Vec<BufferId>>) -> Vec<PathBuf> {
        let is_new = |(dir, _): &(&PathBuf, &Vec<BufferId>)| !before.contains_key(*dir);
        let mut new = self.members.iter().filter(is_new).peekable();
        if new.peek().is_none() {
            return Vec::new();
        }
        let known: HashSet<_> = before.values().flatten().collect();
        new.filter(|(_, files)| files.iter().any(|file| known.contains(file)))
            .map(|(dir, _)| dir.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::WatchDirectories;
    use super::{DIRECTORY_REVALIDATE, FILE_WATCH_DEBOUNCE, LONGEST_DEBOUNCE, PendingRescans};
    use std::path::PathBuf;
    use std::time::Instant;

    #[test]
    fn directory_cache_tracks_membership_and_revalidates_missing_parents() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("missing");
        let path = missing.join("file");
        let now = Instant::now();
        let mut cache = WatchDirectories::default();
        let both = [(1, path.as_path()), (2, path.as_path())];
        let moved = cache.refresh(1, now, both.into_iter());
        assert!(moved.is_empty(), "files just opened are up to date");
        assert_eq!(cache.members[&missing], vec![1, 2]);
        assert!(!cache.needs_refresh(1, now));
        assert!(cache.needs_refresh(2, now));
        assert!(cache.needs_refresh(1, now + DIRECTORY_REVALIDATE));
        std::fs::create_dir(&missing).unwrap();
        let moved = cache.refresh(2, now, [(2, path.as_path())].into_iter());
        assert_eq!(
            cache.members[&std::fs::canonicalize(&missing).unwrap()],
            vec![2]
        );
        cache.invalidate();
        assert!(cache.needs_refresh(2, now));
        // Where the path was canonical already, nothing took its place.
        let canonical = std::fs::canonicalize(&missing).unwrap();
        assert_eq!(moved.contains(&canonical), canonical != missing);
        assert!(cache.refresh(3, now, std::iter::empty()).is_empty());
        assert!(cache.members.is_empty());
        assert!(!cache.needs_refresh(3, now + DIRECTORY_REVALIDATE));
    }

    #[test]
    fn directory_that_is_never_quiet_is_rescanned_all_the_same() {
        let dir = PathBuf::from("busy");
        let start = Instant::now();
        let mut pending = PendingRescans::default();
        let step = FILE_WATCH_DEBOUNCE / 3;
        let mut now = start;
        while now < start + LONGEST_DEBOUNCE {
            pending.changed(dir.clone(), now);
            assert!(pending.take_due(now).is_empty());
            now += step;
        }
        pending.changed(dir.clone(), now);
        assert_eq!(pending.take_due(now), std::slice::from_ref(&dir));
        // One change is waited out as before.
        pending.changed(dir.clone(), now);
        assert!(pending.take_due(now + step).is_empty());
        assert_eq!(pending.take_due(now + FILE_WATCH_DEBOUNCE), [dir]);
        assert!(pending.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn directory_cache_revalidates_retargeted_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a");
        let b = root.path().join("b");
        let alias = root.path().join("alias");
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        std::os::unix::fs::symlink(&a, &alias).unwrap();
        let path = alias.join("file");
        let mut cache = WatchDirectories::default();
        let now = Instant::now();
        cache.refresh(1, now, [(7, path.as_path())].into_iter());
        assert_eq!(cache.members[&a], vec![7]);
        std::fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(&b, &alias).unwrap();
        let later = now + DIRECTORY_REVALIDATE;
        let moved = cache.refresh(1, later, [(7, path.as_path())].into_iter());
        assert_eq!(
            moved,
            std::slice::from_ref(&b),
            "its changes until now are unknown"
        );
        assert_eq!(cache.members[&b], vec![7]);
        assert!(!cache.members.contains_key(&a));
    }
}

#[cfg(test)]
mod performance_probe {
    use crate::{
        ScratchpadApp,
        app::{
            domain::{BufferState, WorkspaceTab},
            services::session_store::SessionStore,
        },
    };
    use eframe::{App, egui};
    use std::{hint::black_box, time::Instant};
    #[test]
    #[ignore = "manual performance measurement"]
    fn many_tab_logic_frames() {
        let root = tempfile::tempdir().unwrap();
        for file_backed in [false, true] {
            let mut app = ScratchpadApp::with_session_store(SessionStore::new(
                root.path().join(if file_backed { "files" } else { "tabs" }),
            ));
            app.set_session_persist_on_drop(false);
            assert!(app.wait_for_background_io_idle_timeout(std::time::Duration::from_secs(10)));
            app.tab_manager.tabs = (0..1_000)
                .map(|i| {
                    WorkspaceTab::new(BufferState::new(
                        format!("{i}.txt"),
                        "hello".into(),
                        file_backed.then(|| root.path().join(format!("{i}.txt"))),
                    ))
                })
                .collect();
            app.tab_manager.active_tab_index = 0;
            app.tab_manager.rebuild_buffer_tab_index();
            let ctx = egui::Context::default();
            let mut frame = eframe::Frame::_new_kittest();
            for _ in 0..3 {
                app.logic(&ctx, &mut frame);
            }
            let mut samples = Vec::new();
            for _ in 0..7 {
                let start = Instant::now();
                for _ in 0..100 {
                    app.logic(black_box(&ctx), &mut frame);
                }
                samples.push(start.elapsed().as_nanos());
            }
            samples.sort_unstable();
            println!(
                "logic_frames files={file_backed} tabs=1000 frames=100 median_ns={} range={}-{}",
                samples[3], samples[0], samples[6]
            );
        }
    }
}
