use super::*;
use notify::event::{CreateKind, Flag, RemoveKind};
use notify::{Config, Error, EventHandler, WatcherKind};

/// A system that watches everything but the `refused` paths.
#[derive(Default)]
struct Pretended {
    /// How long the system takes to refuse.
    refusal: Duration,
    refused: BTreeSet<PathBuf>,
    watched: BTreeSet<PathBuf>,
    attempts: usize,
}

impl Watcher for Pretended {
    fn new<F: EventHandler>(_: F, _: Config) -> notify::Result<Self> {
        Ok(Self::default())
    }
    fn watch(&mut self, path: &Path, _: RecursiveMode) -> notify::Result<()> {
        self.attempts += 1;
        if self.refused.contains(path) {
            std::thread::sleep(self.refusal);
            return Err(Error::path_not_found().add_path(path.to_owned()));
        }
        self.watched.insert(path.to_owned());
        Ok(())
    }
    fn unwatch(&mut self, path: &Path) -> notify::Result<()> {
        if self.watched.remove(path) {
            Ok(())
        } else {
            Err(Error::watch_not_found())
        }
    }
    fn kind() -> WatcherKind {
        WatcherKind::NullWatcher
    }
}

struct Fixture {
    watches: Watches<Pretended>,
    now: Instant,
}

impl Fixture {
    fn watching(dirs: &[&str]) -> Self {
        let now = Instant::now();
        let mut fixture = Self {
            watches: Watches::new(Pretended::default(), now),
            now,
        };
        fixture.want(dirs);
        assert!(fixture.attend().is_empty());
        assert!(fixture.watches.is_complete());
        fixture
    }

    fn want(&mut self, dirs: &[&str]) {
        self.watches.want(dirs.iter().map(PathBuf::from).collect());
    }

    fn refuse(&mut self, dirs: &[&str]) {
        self.watches.watcher.refused = dirs.iter().map(PathBuf::from).collect();
    }

    fn take_in(&mut self, kind: EventKind, path: &str) {
        self.watches
            .take_in(Ok(Event::new(kind).add_path(path.into())));
    }

    fn fail(&mut self, path: &str) {
        self.watches
            .take_in(Err(Error::generic("failed").add_path(path.into())));
    }

    /// What is told next: changes as paths and errors as `!path`.
    fn attend(&mut self) -> Vec<String> {
        self.watches.attend(self.now);
        let tell = |event| match event {
            FileWatchEvent::DirectoryChanged(path) => path.display().to_string(),
            FileWatchEvent::WatchError { path, .. } => {
                format!("!{}", path.unwrap_or_default().display())
            }
        };
        self.watches.take_events().map(tell).collect()
    }

    fn attend_after(&mut self, pause: Duration) -> Vec<String> {
        self.now += pause;
        self.attend()
    }

    /// What the system marks the events of `dir` with.
    fn number(&self, dir: &str) -> u64 {
        self.watches.active[Path::new(dir)].number
    }

    fn watched(&self) -> Vec<&str> {
        let watched = self.watches.watcher.watched.iter();
        watched.map(|path| path.to_str().unwrap()).collect()
    }
}

const CREATED: EventKind = EventKind::Create(CreateKind::File);
const REMOVED: EventKind = EventKind::Remove(RemoveKind::Folder);
const MOVED_AWAY: EventKind = EventKind::Modify(ModifyKind::Name(RenameMode::From));

#[test]
fn many_changes_of_one_directory_are_one_event() {
    let mut fixture = Fixture::watching(&["/a", "/b"]);
    for name in ["/a/1", "/a/2", "/a/3"] {
        fixture.take_in(CREATED, name);
    }
    assert_eq!(fixture.attend(), ["/a"]);
    assert!(fixture.attend().is_empty());
}

#[test]
fn lost_details_count_as_a_change_of_the_directory_or_of_all_if_it_is_not_known() {
    let mut fixture = Fixture::watching(&["/a", "/b"]);
    let lost = Event::new(EventKind::Other).set_flag(Flag::Rescan);
    fixture.watches.take_in(Ok(lost.clone()));
    assert_eq!(fixture.attend(), ["/a", "/b"]);

    let mut of_b = lost;
    of_b.attrs.set_user_data(fixture.number("/b"));
    fixture.watches.take_in(Ok(of_b.clone()));
    assert_eq!(fixture.attend(), ["/b"]);

    // The watch that lost them is not the one there is now.
    fixture.take_in(REMOVED, "/b");
    assert_eq!(fixture.attend_after(RETRY), ["/b"]);
    fixture.watches.take_in(Ok(of_b));
    assert!(fixture.attend().is_empty());
}

#[test]
fn directory_gone_from_a_watched_one_is_released_and_watched_again() {
    for gone in [REMOVED, MOVED_AWAY] {
        let mut fixture = Fixture::watching(&["/a", "/a/b"]);
        fixture.refuse(&["/a/b"]);
        fixture.take_in(gone, "/a/b");
        assert_eq!(fixture.watches.take_events().count(), 2);
        // The system may still watch it under another name.
        assert_eq!(fixture.watched(), ["/a"]);
        assert_eq!(fixture.attend_after(RETRY), ["!/a/b"]);
        assert!(fixture.attend_after(RETRY).is_empty(), "told again");
        fixture.refuse(&[]);
        assert_eq!(fixture.attend_after(RETRY), ["/a/b"]);
        assert_eq!(fixture.watched(), ["/a", "/a/b"]);
    }
}

#[test]
fn failing_watch_is_told_once_until_it_has_lasted() {
    let mut fixture = Fixture::watching(&["/a", "/b"]);
    fixture.fail("/a");
    assert_eq!(fixture.attend_after(RETRY), ["!/a", "/a"]);
    for _ in 0..3 {
        fixture.fail("/a");
        assert_eq!(fixture.attend_after(RETRY), ["/a"]);
    }
    for _ in 0..3 {
        assert!(fixture.attend_after(LOOK).is_empty());
    }
    fixture.fail("/a");
    assert_eq!(fixture.attend(), ["!/a", "/a"]);
}

#[test]
fn missing_directory_is_tried_by_the_clock_and_not_by_other_changes() {
    let mut fixture = Fixture::watching(&["/a"]);
    fixture.refuse(&["/b"]);
    fixture.want(&["/a", "/b"]);
    assert_eq!(fixture.attend(), ["!/b"]);
    let attempts = fixture.watches.watcher.attempts;
    for _ in 0..100 {
        fixture.take_in(CREATED, "/a/1");
        assert_eq!(fixture.attend(), ["/a"]);
    }
    assert_eq!(fixture.watches.watcher.attempts, attempts);
    assert_eq!(
        fixture.watches.next_due(fixture.now),
        Some(fixture.now + RETRY)
    );
    fixture.attend_after(RETRY);
    assert_eq!(fixture.watches.watcher.attempts, attempts + 1);
}

#[test]
fn directory_that_is_slow_to_fail_is_tried_less_often() {
    let mut fixture = Fixture::watching(&["/a"]);
    fixture.refuse(&["/b"]);
    fixture.watches.watcher.refusal = RETRY / 5;
    fixture.want(&["/a", "/b"]);
    assert_eq!(fixture.attend(), ["!/b"]);
    let due = fixture.watches.next_due(fixture.now).unwrap();
    assert!(due >= fixture.now + RETRY * 2);
    // A new choice of directories is not held up by that.
    fixture.want(&["/b", "/c"]);
    assert_eq!(fixture.watches.next_due(fixture.now), Some(fixture.now));
}

#[test]
fn nothing_is_due_without_directories() {
    let mut fixture = Fixture::watching(&["/a"]);
    assert!(fixture.watches.next_due(fixture.now).is_some());
    fixture.want(&[]);
    assert_eq!(fixture.watches.next_due(fixture.now), None);
    assert!(fixture.watched().is_empty());
}

#[test]
fn event_of_a_directory_no_longer_wanted_is_ignored() {
    let mut fixture = Fixture::watching(&["/a", "/b"]);
    fixture.want(&["/b"]);
    fixture.take_in(CREATED, "/a/1");
    fixture.fail("/a");
    assert!(fixture.attend().is_empty());
}

#[test]
fn error_about_no_directory_is_told() {
    let mut fixture = Fixture::watching(&["/a"]);
    fixture.watches.take_in(Err(Error::generic("failed")));
    assert_eq!(fixture.attend(), ["!"]);
    assert!(fixture.watches.is_complete());
}
