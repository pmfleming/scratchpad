use super::watches::RETRY;
use super::{BTreeSet, FileWatchEvent, FileWatchService, Message, PathBuf, mpsc, watch_loop};
use std::time::{Duration, Instant};
use std::{fs, path::Path, thread};

const PATIENCE: Duration = Duration::from_secs(10);

#[test]
fn notifications_rearm_and_follow_replacement_roots() {
    let root = tempfile::tempdir().unwrap();
    let first = made(root.path().join("first λ"));
    let second = made(root.path().join("second 🦀"));
    let mut service = watching([first.clone()]);
    wait_for_change(&mut service, &first);
    wait_for_change(&mut service, &first);
    service.set_watched_directories(BTreeSet::from([second.clone()]));
    wait_for_change(&mut service, &second);
}

#[test]
fn caller_is_woken_once_events_are_there() {
    let root = tempfile::tempdir().unwrap();
    let (woken, wakes) = mpsc::channel();
    let mut service = FileWatchService::new(move || woken.send(()).unwrap());
    let missing = root.path().join("missing");
    service.set_watched_directories(BTreeSet::from([missing]));
    assert!(wakes.recv_timeout(PATIENCE).is_ok(), "not woken");
    assert_eq!(service.drain_events().len(), 1);
    assert!(wakes.recv_timeout(RETRY * 2).is_err(), "woken for nothing");
}

#[test]
fn directory_is_reported_as_it_was_spelled() {
    let root = tempfile::tempdir().unwrap();
    for dir in [
        root.path().to_owned(),
        fs::canonicalize(root.path()).unwrap(),
    ] {
        wait_for_change(&mut watching([dir.clone()]), &dir);
    }
}

#[test]
fn notifications_reach_more_directories_than_one_windows_wait_can() {
    let root = tempfile::tempdir().unwrap();
    let directories: Vec<_> = (0..130)
        .map(|index| made(root.path().join(format!("directory-{index:03}"))))
        .collect();
    let last = directories[129].clone();
    wait_for_change(&mut watching(directories), &last);
}

#[test]
fn missing_directory_is_reported_once_and_watched_when_it_appears() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("later");
    let mut service = watching([dir.clone()]);
    wait_for(
        &mut service,
        |event| matches!(event, FileWatchEvent::WatchError { path: Some(path), .. } if *path == dir),
    );
    thread::sleep(RETRY * 3);
    assert!(service.drain_events().is_empty(), "reported again");
    made(dir.clone());
    // Found without a change inside it.
    wait_for(&mut service, |event| is_change(event, &dir));
    wait_for_change(&mut service, &dir);
}

#[test]
fn replaced_directory_is_watched_again() {
    let root = tempfile::tempdir().unwrap();
    let dir = made(root.path().join("replaced"));
    let mut service = watching([dir.clone()]);
    wait_for_change(&mut service, &dir);
    fs::remove_dir_all(&dir).unwrap();
    // The name is free only once the watch has let go of the old directory.
    let deadline = Instant::now() + PATIENCE;
    while let Err(error) = fs::create_dir(&dir) {
        assert!(Instant::now() < deadline, "{error}");
        thread::sleep(Duration::from_millis(20));
    }
    wait_for_change(&mut service, &dir);
}

/// The watch goes with the directory that was moved, and nothing says so.
#[test]
fn directory_that_takes_the_place_of_a_moved_one_is_watched() {
    let root = tempfile::tempdir().unwrap();
    let dir = made(root.path().join("notes"));
    let moved = root.path().join("moved");
    let mut service = watching([dir.clone()]);
    wait_for_change(&mut service, &dir);
    fs::rename(&dir, &moved).unwrap();
    made(dir.clone());
    wait_for_change(&mut service, &dir);
    thread::sleep(super::watches::LOOK * 2);
    service.drain_events();
    fs::write(moved.join("elsewhere.txt"), "x").unwrap();
    thread::sleep(RETRY);
    assert!(
        service.drain_events().is_empty(),
        "the moved one is still watched"
    );
    fs::remove_dir_all(&moved).unwrap();
}

#[test]
fn burst_of_changes_does_not_end_the_watch() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().to_owned();
    let mut service = watching([dir.clone()]);
    wait_for_change(&mut service, &dir);
    for index in 0..3000 {
        fs::write(dir.join(format!("a-rather-long-name-{index:060}")), "x").unwrap();
    }
    wait_for(&mut service, |event| is_change(event, &dir));
    thread::sleep(Duration::from_millis(500));
    wait_for_change(&mut service, &dir);
}

#[test]
fn stop_terminates_idle_and_active_watchers() {
    let root = tempfile::tempdir().unwrap();
    for directories in [BTreeSet::new(), BTreeSet::from([root.path().to_owned()])] {
        let (messages, incoming) = mpsc::channel();
        let (events, _received) = mpsc::channel();
        let (finished, completion) = mpsc::channel();
        let notified = messages.clone();
        let worker = thread::spawn(move || {
            watch_loop(&incoming, notified, &events, &|| {}).unwrap();
            finished.send(()).unwrap();
        });
        messages.send(Message::SetDirectories(directories)).unwrap();
        messages.send(Message::Stop).unwrap();
        let stopped = completion.recv_timeout(PATIENCE);
        assert!(stopped.is_ok(), "the watcher did not stop");
        assert!(worker.join().is_ok(), "the watcher panicked");
    }
}

fn made(dir: PathBuf) -> PathBuf {
    fs::create_dir(&dir).unwrap();
    dir
}

fn watching(directories: impl IntoIterator<Item = PathBuf>) -> FileWatchService {
    let mut service = FileWatchService::new(|| {});
    service.set_watched_directories(directories.into_iter().collect());
    service
}

fn is_change(event: &FileWatchEvent, directory: &Path) -> bool {
    matches!(event, FileWatchEvent::DirectoryChanged(path) if path == directory)
}

fn wait_for(service: &mut FileWatchService, is_wanted: impl Fn(&FileWatchEvent) -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !service.drain_events().iter().any(&is_wanted) {
        assert!(Instant::now() < deadline, "nothing was reported");
        thread::sleep(Duration::from_millis(20));
    }
}

fn wait_for_change(service: &mut FileWatchService, directory: &Path) {
    service.drain_events();
    let deadline = Instant::now() + PATIENCE;
    let mut generation = 0;
    loop {
        // Repeat the stimulus until the directory is watched; no fixed sleep
        // is assumed sufficient for the asynchronous watcher.
        fs::write(directory.join("probe.txt"), generation.to_string()).unwrap();
        if service
            .drain_events()
            .iter()
            .any(|event| is_change(event, directory))
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "no notification for {directory:?}"
        );
        generation += 1;
        thread::sleep(Duration::from_millis(50));
    }
}
