use super::*;
use notify::event::{CreateKind, Flag, RemoveKind};
use notify::{Config, Error, EventHandler, EventKind, WatcherKind};

/// Watches everything but the paths in `refused`, which the tests change.
#[derive(Default)]
struct Pretended {
    refused: BTreeSet<PathBuf>,
}

impl Watcher for Pretended {
    fn new<F: EventHandler>(_: F, _: Config) -> notify::Result<Self> {
        Ok(Self::default())
    }
    fn watch(&mut self, path: &Path, _: RecursiveMode) -> notify::Result<()> {
        if self.refused.contains(path) {
            return Err(Error::path_not_found().add_path(path.to_owned()));
        }
        Ok(())
    }
    fn unwatch(&mut self, _: &Path) -> notify::Result<()> {
        Ok(())
    }
    fn kind() -> WatcherKind {
        WatcherKind::NullWatcher
    }
}

fn watching(dirs: &[&str]) -> Watches<Pretended> {
    let mut watches = Watches::new(Pretended::default());
    watches.want(dirs.iter().map(PathBuf::from).collect());
    watches.watch_missing();
    assert!(watches.is_complete());
    assert!(told(&mut watches).is_empty());
    watches
}

/// The reported changes as paths and the errors as `!path`.
fn told(watches: &mut Watches<Pretended>) -> Vec<String> {
    watches
        .take_events()
        .map(|event| match event {
            FileWatchEvent::DirectoryChanged(path) => path.display().to_string(),
            FileWatchEvent::WatchError { path, .. } => {
                format!("!{}", path.unwrap_or_default().display())
            }
        })
        .collect()
}

fn about(kind: EventKind, path: &str) -> notify::Result<Event> {
    Ok(Event::new(kind).add_path(path.into()))
}

#[test]
fn many_changes_of_one_directory_are_one_event() {
    let mut watches = watching(&["/a", "/b"]);
    for name in ["/a/1", "/a/2", "/a/3"] {
        watches.take_in(about(EventKind::Create(CreateKind::File), name));
    }
    assert_eq!(told(&mut watches), ["/a"]);
    assert!(told(&mut watches).is_empty());
}

#[test]
fn lost_details_count_as_a_change_of_every_directory() {
    let mut watches = watching(&["/a", "/b"]);
    watches.take_in(Ok(Event::new(EventKind::Other).set_flag(Flag::Rescan)));
    assert_eq!(told(&mut watches), ["/a", "/b"]);
}

#[test]
fn removed_directory_inside_a_watched_one_is_watched_again() {
    let mut watches = watching(&["/a", "/a/b"]);
    watches.watcher.refused.insert("/a/b".into());
    watches.take_in(about(EventKind::Remove(RemoveKind::Folder), "/a/b"));
    watches.watch_missing();
    assert!(!watches.is_complete());
    assert_eq!(told(&mut watches), ["/a", "/a/b"]);
    watches.watch_missing();
    assert!(told(&mut watches).is_empty(), "the error was repeated");
    watches.watcher.refused.clear();
    watches.watch_missing();
    assert!(watches.is_complete());
    assert_eq!(told(&mut watches), ["/a/b"]);
}

#[test]
fn failed_watch_is_reported_and_begun_again() {
    let mut watches = watching(&["/a", "/b"]);
    watches.take_in(Err(Error::generic("failed").add_path("/a".into())));
    assert_eq!(told(&mut watches), ["!/a", "/a"]);
    assert!(!watches.is_complete());
    watches.watch_missing();
    assert!(watches.is_complete());
    assert_eq!(told(&mut watches), ["/a"]);
}

#[test]
fn event_of_a_directory_no_longer_wanted_is_ignored() {
    let mut watches = watching(&["/a", "/b"]);
    watches.want(BTreeSet::from(["/b".into()]));
    watches.take_in(about(EventKind::Create(CreateKind::File), "/a/1"));
    watches.take_in(Err(Error::generic("failed").add_path("/a".into())));
    assert!(told(&mut watches).is_empty());
}

#[test]
fn error_about_no_directory_is_reported() {
    let mut watches = watching(&["/a"]);
    watches.take_in(Err(Error::generic("failed")));
    assert_eq!(told(&mut watches), ["!"]);
    assert!(watches.is_complete());
}
