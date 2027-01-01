use super::{ScratchpadApp, runtime_state::FileWatchState};
use crate::app::domain::BufferId;
use crate::app::services::file_controller::FileController;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A directory is rescanned once it has been quiet for this long.
pub(super) const FILE_WATCH_DEBOUNCE: Duration = Duration::from_millis(150);
/// One that never is, say because a log is written there, is rescanned this
/// long after the first change.
const LONGEST_DEBOUNCE: Duration = Duration::from_secs(1);

impl ScratchpadApp {
    pub(crate) fn poll_file_watcher(&mut self, ctx: &egui::Context) {
        self.state.file_watch.repaint.bind(ctx);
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
        let watch = &mut self.state.file_watch;
        if let Some(places) = watch.places.take() {
            watch.place_directories(places, now);
        }
        let generation = self.tab_manager.open_files_generation;
        if !watch.directories.needs_refresh(generation, now) {
            return;
        }
        let paths = self
            .tab_manager
            .tabs
            .iter()
            .flat_map(|tab| tab.buffers())
            .filter_map(|buffer| buffer.path.as_deref().map(|path| (buffer.id, path)));
        let folders = watch.directories.refresh(generation, now, paths);
        if folders.is_empty() {
            watch.place_directories(folders, now);
        } else {
            watch.places.ask(folders);
        }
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
// symlinks.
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

/// A lookup that took longer than this may have missed changes in the folders
/// it was for, which were not watched meanwhile.
const LONG_LOOKUP: Duration = Duration::from_secs(1);

impl FileWatchState {
    /// Watches the directories that were asked for, which are at `places`.
    fn place_directories(&mut self, places: Vec<PathBuf>, now: Instant) {
        for dir in self.directories.place(places, now) {
            self.pending_file_watch_rescans.changed(dir, now);
        }
        let dirs = self.directories.members.keys().cloned().collect();
        self.set_watched_file_directories(dirs);
    }
}

#[derive(Default)]
pub(super) struct WatchDirectories {
    generation: Option<u64>,
    refresh_at: Option<Instant>,
    /// The folders whose places are being looked up.
    asked: Option<Asked>,
    members: HashMap<PathBuf, Vec<BufferId>>,
}

struct Asked {
    since: Instant,
    /// The files of each folder, in the order the folders were asked for.
    files: Vec<Vec<BufferId>>,
}

impl WatchDirectories {
    pub(super) fn invalidate(&mut self) {
        self.generation = None;
    }

    fn needs_refresh(&self, generation: u64, now: Instant) -> bool {
        self.asked.is_none()
            && (self.generation != Some(generation) || self.refresh_at.is_some_and(|at| now >= at))
    }

    /// Begins anew with the folders of `paths`, which are returned to be looked
    /// up. Until [`Self::place`] is told where they are, those known stay.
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
        let (folders, files) = parents
            .into_iter()
            .map(|(parent, ids)| (parent.to_path_buf(), ids))
            .unzip();
        self.generation = Some(generation);
        self.asked = Some(Asked { since: now, files });
        folders
    }

    /// Takes in the places of the folders asked for. Returns the directories
    /// that files known before are in now instead of another one: what happened
    /// there until it is watched is not known.
    fn place(&mut self, places: Vec<PathBuf>, now: Instant) -> Vec<PathBuf> {
        let Some(asked) = self.asked.take() else {
            return Vec::new();
        };
        let before = std::mem::take(&mut self.members);
        for (place, ids) in places.into_iter().zip(asked.files) {
            self.members.entry(place).or_default().extend(ids);
        }
        self.refresh_at = (!self.members.is_empty()).then_some(now + DIRECTORY_REVALIDATE);
        if now.duration_since(asked.since) > LONG_LOOKUP {
            let is_new = |dir: &&PathBuf| !before.contains_key(*dir);
            return self.members.keys().filter(is_new).cloned().collect();
        }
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
    use super::{
        DIRECTORY_REVALIDATE, FILE_WATCH_DEBOUNCE, LONG_LOOKUP, LONGEST_DEBOUNCE, PendingRescans,
    };
    use crate::app::services::{folder_places::FolderPlaces, repaint::RepaintSignal};
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    /// Looks the folders of `paths` up and returns what `place` does.
    fn refresh(
        cache: &mut WatchDirectories,
        generation: u64,
        now: Instant,
        paths: &[(u64, &Path)],
    ) -> Vec<PathBuf> {
        let places = FolderPlaces::new(RepaintSignal::default());
        places.ask(cache.refresh(generation, now, paths.iter().copied()));
        cache.place(places.wait(), now)
    }

    #[test]
    fn known_directories_stay_while_others_are_looked_up() {
        let now = Instant::now();
        let [a, b] = ["/a/1", "/b/2"].map(Path::new);
        let places = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        let mut cache = WatchDirectories::default();
        cache.refresh(1, now, [(1, a)].into_iter());
        cache.place(places(&["/a"]), now);

        let asked = cache.refresh(2, now, [(1, a), (2, b)].into_iter());
        assert_eq!(cache.members[Path::new("/a")], [1]);
        assert!(!cache.needs_refresh(3, now), "one lookup at a time");
        let moved = cache.place(asked, now);
        assert!(moved.is_empty(), "looked up at once");
        assert_eq!(cache.members[Path::new("/b")], [2]);
        assert!(cache.needs_refresh(3, now));

        // An error of the watcher in between is not forgotten.
        let asked = cache.refresh(3, now, [(1, a)].into_iter());
        cache.invalidate();
        cache.place(asked, now);
        assert!(cache.needs_refresh(3, now));

        let asked = cache.refresh(4, now, [(1, a), (2, b)].into_iter());
        let moved = cache.place(asked, now + LONG_LOOKUP * 2);
        assert_eq!(moved, places(&["/b"]), "it may have changed meanwhile");
    }

    #[test]
    fn directory_cache_tracks_membership_and_revalidates_missing_parents() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("missing");
        let path = missing.join("file");
        let now = Instant::now();
        let mut cache = WatchDirectories::default();
        let both = [(1, path.as_path()), (2, path.as_path())];
        let moved = refresh(&mut cache, 1, now, &both);
        assert!(moved.is_empty(), "files just opened are up to date");
        assert_eq!(cache.members[&missing], vec![1, 2]);
        assert!(!cache.needs_refresh(1, now));
        assert!(cache.needs_refresh(2, now));
        assert!(cache.needs_refresh(1, now + DIRECTORY_REVALIDATE));
        std::fs::create_dir(&missing).unwrap();
        let moved = refresh(&mut cache, 2, now, &[(2, path.as_path())]);
        assert_eq!(
            cache.members[&std::fs::canonicalize(&missing).unwrap()],
            vec![2]
        );
        cache.invalidate();
        assert!(cache.needs_refresh(2, now));
        // Where the path was canonical already, nothing took its place.
        let canonical = std::fs::canonicalize(&missing).unwrap();
        assert_eq!(moved.contains(&canonical), canonical != missing);
        assert!(refresh(&mut cache, 3, now, &[]).is_empty());
        assert!(cache.members.is_empty());
        assert!(!cache.needs_refresh(3, now + DIRECTORY_REVALIDATE));
    }

    /// Nothing else makes an idle window draw for up to a minute.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn change_on_disk_wakes_an_idle_window() {
        use crate::app::app_state::test_support::{test_app, wait_for_background_io};
        use crate::app::services::file_controller::FileController;
        use std::sync::mpsc;
        use std::time::Duration;
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("open.txt");
        std::fs::write(&path, "text").unwrap();
        let mut app = test_app(root.path());
        FileController::open_paths_async(&mut app, vec![path.clone()]);
        wait_for_background_io(&mut app);
        let ctx = eframe::egui::Context::default();
        let (woken, wakes) = mpsc::channel();
        ctx.set_request_repaint_callback(move |_| {
            let _ = woken.send(());
        });
        // The directory is watched some time after the file is opened.
        let wakes_for_a_change = (0..20).any(|change| {
            app.poll_file_watcher(&ctx);
            for _ in 0..3 {
                let mut output = ctx.run_ui(eframe::egui::RawInput::default(), |_| {});
                output.textures_delta.clear();
            }
            while wakes.try_recv().is_ok() {}
            std::fs::write(&path, change.to_string()).unwrap();
            wakes.recv_timeout(Duration::from_millis(500)).is_ok()
                && !app
                    .state
                    .file_watch
                    .file_watch_service
                    .drain_events()
                    .is_empty()
        });
        assert!(wakes_for_a_change);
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
        refresh(&mut cache, 1, now, &[(7, path.as_path())]);
        assert_eq!(cache.members[&a], vec![7]);
        std::fs::remove_file(&alias).unwrap();
        std::os::unix::fs::symlink(&b, &alias).unwrap();
        let later = now + DIRECTORY_REVALIDATE;
        let moved = refresh(&mut cache, 1, later, &[(7, path.as_path())]);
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
