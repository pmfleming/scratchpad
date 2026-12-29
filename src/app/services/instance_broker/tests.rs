use super::runtime::endpoint_file;
use super::{ElectionResult, LaunchRequest, PrimaryInstance};
use crate::app::startup::StartupOptions;
use std::assert_matches;
use std::fs::OpenOptions;
use std::time::{Duration, Instant};

fn request(id: u128) -> LaunchRequest {
    LaunchRequest {
        invocation_id: id,
        sender_pid: std::process::id(),
        options: StartupOptions::default(),
        activate: true,
    }
}

#[test]
fn ownership_lock_prevents_a_second_primary() {
    let directory = tempfile::tempdir().unwrap();
    let primary = PrimaryInstance::elect(directory.path(), &request(1)).unwrap();
    assert!(matches!(primary, ElectionResult::Primary(_)));

    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(directory.path().join("instance.lock"))
        .unwrap();
    assert_matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock));
}

#[test]
fn primary_listener_accepts_a_forwarded_request() {
    let directory = tempfile::tempdir().unwrap();
    let ElectionResult::Primary(primary) =
        PrimaryInstance::elect(directory.path(), &request(1)).unwrap()
    else {
        panic!("first election should become primary");
    };
    let context = eframe::egui::Context::default();
    let inbox = primary.start(&context).unwrap();

    let forwarded = std::thread::spawn({
        let root = directory.path().to_path_buf();
        move || PrimaryInstance::elect(&root, &request(2)).unwrap()
    })
    .join()
    .unwrap();
    assert!(matches!(forwarded, ElectionResult::Forwarded));

    let deadline = Instant::now() + Duration::from_secs(1);
    loop {
        if let Ok(received) = inbox.try_recv() {
            assert_eq!(received.invocation_id, 2);
            break;
        }
        assert!(Instant::now() < deadline, "forwarded request not delivered");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_window_listens_under_a_name_that_nobody_could_have_taken() {
    let directory = tempfile::tempdir().unwrap();
    let name = || std::fs::read_to_string(endpoint_file(directory.path())).unwrap();
    let first = PrimaryInstance::elect(directory.path(), &request(1)).unwrap();
    let first_name = name();
    drop(first);
    // Another program takes the name that was left behind.
    let taken = super::transport::bind_listener(&first_name);

    let deadline = Instant::now() + Duration::from_secs(1);
    let next = loop {
        match PrimaryInstance::elect(directory.path(), &request(2)) {
            Ok(next @ ElectionResult::Primary(_)) => break next,
            _ => assert!(Instant::now() < deadline, "the next window did not start"),
        }
    };
    assert_ne!(name(), first_name);
    let forwarded = PrimaryInstance::elect(directory.path(), &request(3)).unwrap();
    assert!(matches!(forwarded, ElectionResult::Forwarded));
    drop((taken, next));
}

#[test]
fn a_launch_that_reads_an_old_name_waits_for_the_new_one() {
    let directory = tempfile::tempdir().unwrap();
    let primary = PrimaryInstance::elect(directory.path(), &request(1)).unwrap();
    let file = endpoint_file(directory.path());
    let name = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, "scratchpad-nobody-listens-here").unwrap();
    let launch = std::thread::spawn({
        let root = directory.path().to_path_buf();
        move || PrimaryInstance::elect(&root, &request(2)).unwrap()
    });
    std::thread::sleep(Duration::from_millis(100));
    std::fs::write(&file, name).unwrap();
    assert!(matches!(launch.join().unwrap(), ElectionResult::Forwarded));
    drop(primary);
}

/// Programs that connect and send nothing, or only a part, or do not take the
/// answer, hold up a launch no longer than their time.
#[test]
fn a_silent_program_does_not_keep_a_launch_waiting() {
    use std::io::Write as _;

    let directory = tempfile::tempdir().unwrap();
    let primary = PrimaryInstance::elect(directory.path(), &request(1)).unwrap();
    let name = std::fs::read_to_string(endpoint_file(directory.path())).unwrap();
    let silent = super::transport::connect(&name).unwrap();
    let mut halting = super::transport::connect(&name).unwrap();
    halting.write_all(&[9, 0]).unwrap();

    let started = Instant::now();
    let forwarded = PrimaryInstance::elect(directory.path(), &request(2)).unwrap();
    assert!(matches!(forwarded, ElectionResult::Forwarded));
    assert!(started.elapsed() < 6 * super::transport::CONNECTION_TIMEOUT);
    drop((silent, halting, primary));
}

#[test]
fn a_launch_with_many_files_arrives_whole() {
    use crate::app::startup::StartupOptions;

    let directory = tempfile::tempdir().unwrap();
    let ElectionResult::Primary(primary) =
        PrimaryInstance::elect(directory.path(), &request(1)).unwrap()
    else {
        panic!("first election should become primary");
    };
    let inbox = primary.start(&eframe::egui::Context::default()).unwrap();
    let files: Vec<_> = (0..20_000)
        .map(|n| directory.path().join(format!("{n}.txt")))
        .collect();
    let launch = LaunchRequest {
        options: StartupOptions {
            files,
            ..StartupOptions::default()
        },
        ..request(2)
    };
    let forwarded = PrimaryInstance::elect(directory.path(), &launch).unwrap();
    assert!(matches!(forwarded, ElectionResult::Forwarded));
    assert_eq!(
        inbox.try_recv().unwrap().options.files,
        launch.options.files
    );
}

#[test]
fn clean_request_is_rejected_by_primary() {
    let request = LaunchRequest {
        options: StartupOptions::clean(),
        ..request(3)
    };
    let validation = request.validate_for_existing_primary();
    assert_matches!(validation, Err(reason) if reason.contains("/clean"));
}

#[cfg(target_os = "linux")]
#[test]
fn only_a_peer_of_the_same_user_is_accepted() {
    use super::transport;
    use interprocess::local_socket::traits::Listener as _;
    use rustix::process::{Uid, geteuid};

    let endpoint = format!("scratchpad-peer-test-{}", std::process::id());
    let listener = transport::bind_listener(&endpoint).unwrap();
    let client = transport::connect(&endpoint).expect("the test's own listener is accepted");
    let server = listener.accept().unwrap();

    let stranger = Uid::from_raw(geteuid().as_raw() + 1);
    for stream in [&client, &server] {
        assert!(transport::require_peer(stream, geteuid()).is_ok());
        assert_matches!(
            transport::require_peer(stream, stranger),
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied
        );
    }
}
