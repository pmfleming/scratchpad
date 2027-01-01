use super::{FilePath, Path, PathMatch, Place, io, paths_match};
use std::fs::{hard_link, remove_file, write};

/// A name without an absolute form: what is left when the current directory
/// cannot be read.
fn unanchored(name: &str) -> FilePath {
    FilePath(name.into())
}

#[test]
fn relative_path_is_anchored_to_the_current_directory() {
    let base = std::env::current_dir().unwrap();
    assert_eq!(
        FilePath::new(Path::new("notes")),
        FilePath::new(&base.join("notes"))
    );
}

#[test]
fn name_is_its_exact_spelling() {
    let root = tempfile::tempdir().unwrap();
    let name = |name: &str| FilePath::new(&root.path().join(name));
    write(root.path().join("a"), "one file").unwrap();
    for other in ["./a", ".//a", "A"] {
        assert_ne!(name("a"), name(other), "{other}");
    }
    assert!(name("a").is_same_file(&name("./a")));
    assert_eq!(name("a"), name("a"));
}

#[test]
fn missing_file_is_the_file_of_no_other_name() {
    let root = tempfile::tempdir().unwrap();
    let name = |name: &str| FilePath::new(&root.path().join(name));
    write(root.path().join("present"), "text").unwrap();
    for missing in ["missing", "present/below_a_file", "no_folder/a"] {
        assert_eq!(Place::of(&name(missing)), Place::Missing, "{missing}");
        assert_eq!(
            name(missing).compare(&name(missing)),
            PathMatch::SameLocation
        );
        for other in ["present", "other", "./missing", "Missing"] {
            assert_eq!(name(missing).compare(&name(other)), PathMatch::Different);
            assert_eq!(name(other).compare(&name(missing)), PathMatch::Different);
        }
    }
}

#[test]
fn hard_links_match_but_replacements_do_not_reuse_stale_identity() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a");
    let b = root.path().join("b");
    write(&a, "one").unwrap();
    hard_link(&a, &b).unwrap();
    let [first, alias] = [&a, &b].map(|path| FilePath::new(path));
    assert_eq!(first.compare(&alias), PathMatch::SameFile);
    remove_file(&a).unwrap();
    write(&a, "replacement").unwrap();
    assert_eq!(first.compare(&alias), PathMatch::Different);
    assert_eq!(first.compare(&FilePath::new(&a)), PathMatch::SameLocation);
}

/// The name that a handle has in `/proc` leads to a file even after the name
/// it was opened by is gone, when no place can be told for it any more.
#[cfg(target_os = "linux")]
#[test]
fn file_that_opens_is_compared_though_its_place_is_unknown() {
    use std::os::fd::AsRawFd;
    let root = tempfile::tempdir().unwrap();
    let [opened, kept, other] = ["opened", "kept", "other"].map(|name| root.path().join(name));
    write(&opened, "text").unwrap();
    write(&other, "other").unwrap();
    hard_link(&opened, &kept).unwrap();
    let handle = std::fs::File::open(&opened).unwrap();
    remove_file(&opened).unwrap();
    let by_handle = format!("/proc/self/fd/{}", handle.as_raw_fd());
    let by_handle = FilePath::new(Path::new(&by_handle));
    assert_eq!(Place::of(&by_handle), Place::Missing);
    assert_eq!(
        by_handle.compare(&FilePath::new(&kept)),
        PathMatch::SameFile
    );
    assert_eq!(
        by_handle.compare(&FilePath::new(&other)),
        PathMatch::Different
    );
}

#[cfg(unix)]
#[test]
fn native_bytes_do_not_collide() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join(OsString::from_vec(vec![0xff]));
    let b = root.path().join(OsString::from_vec(vec![0xfe]));
    write(&a, "a").unwrap();
    write(&b, "b").unwrap();
    assert_eq!(a.to_string_lossy(), b.to_string_lossy());
    assert_ne!(FilePath::new(&a), FilePath::new(&b));
    assert!(!paths_match(&a, &b));
}

#[cfg(unix)]
#[test]
fn symlink_changes_and_parent_components_are_rechecked() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a");
    let b = root.path().join("b");
    let link = root.path().join("link");
    std::fs::create_dir_all(a.join("child")).unwrap();
    std::fs::create_dir(&b).unwrap();
    write(a.join("file"), "a").unwrap();
    write(root.path().join("file"), "other").unwrap();
    symlink(a.join("child"), &link).unwrap();
    let linked = FilePath::new(&link.join("../file"));
    let [in_a, in_root] = [&a, root.path()].map(|dir| FilePath::new(&dir.join("file")));
    assert_eq!(linked.compare(&in_a), PathMatch::SameLocation);
    assert_eq!(linked.compare(&in_root), PathMatch::Different);
    remove_file(&link).unwrap();
    symlink(&b, &link).unwrap();
    assert_eq!(linked.compare(&in_a), PathMatch::Different);
    assert_eq!(linked.compare(&in_root), PathMatch::SameLocation);
}

#[test]
fn failed_look_is_neither_missing_nor_an_answer() {
    let root = tempfile::tempdir().unwrap();
    let present = FilePath::new(&root.path().join("present"));
    let missing = FilePath::new(&root.path().join("missing"));
    write(present.as_path(), "text").unwrap();
    // A NUL is invalid on every platform, and no name of a missing file.
    let invalid = FilePath::new(&root.path().join("invalid\0name"));
    let expected = std::fs::canonicalize(invalid.as_path()).unwrap_err().kind();
    assert_ne!(expected, io::ErrorKind::NotFound);
    assert_eq!(Place::of(&invalid), Place::Unknown(expected));
    for doubtful in [&invalid, &unanchored("relative")] {
        for (left, right) in [(doubtful, &present), (&present, doubtful)] {
            assert_eq!(left.compare(right), PathMatch::Unknown);
            assert!(!left.is_same_file(right));
        }
    }
    // Whatever the other is, it is not the file of a name that has none.
    assert_eq!(invalid.compare(&missing), PathMatch::Different);
}

#[test]
fn path_work_is_counted_per_comparison() {
    use super::probe_counts::{PathProbes, take};
    let root = tempfile::tempdir().unwrap();
    let _ = take();
    let [a, b] = ["a", "b"].map(|name| FilePath::new(&root.path().join(name)));
    assert_eq!(take(), PathProbes::default(), "a name needs no disk");
    for path in [&a, &b] {
        write(path.as_path(), "text").unwrap();
    }
    assert_eq!(a.compare(&b), PathMatch::Different);
    let counted = PathProbes {
        compared: 1,
        canonicalized: 2,
        identities: 1,
        observed: 0,
    };
    assert_eq!(take(), counted);
    assert_eq!(counted.filesystem(), 6);
}

/// A path compared with itself is decided by its spelling, whether or not a
/// file is there.
#[test]
fn equal_spellings_are_compared_without_the_filesystem() {
    use super::probe_counts::take;
    let root = tempfile::tempdir().unwrap();
    let present = root.path().join("present");
    write(&present, "text").unwrap();
    for name in ["present", "missing", "invalid\0name"] {
        let path = root.path().join(name);
        let _ = take();
        let [left, right] = [0; 2].map(|_| FilePath::new(&path));
        assert_eq!(left.compare(&right), PathMatch::SameLocation, "{name:?}");
        assert!(paths_match(&path, &path));
        let work = take();
        assert_eq!((work.compared, work.filesystem()), (2, 0), "{name:?}");
    }
    // Without an absolute form, not even the same spelling is a match.
    let relative = unanchored("relative");
    assert_eq!(relative.compare(&relative), PathMatch::Unknown);
    assert_eq!(take().filesystem(), 0);
    assert!(paths_match(&present, &root.path().join("./present")));
    assert_eq!(take().filesystem(), 2);
}
