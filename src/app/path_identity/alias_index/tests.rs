use super::{AliasIndex, FilePath, ObservedPath, SeenFile};
use crate::app::app_state::test_support::write_file;
use std::fs::{hard_link, remove_file};
use std::path::Path;

/// Paths under `root`, looked at now, each kept with its own name.
fn index_of<const N: usize>(root: &Path, names: [&'static str; N]) -> AliasIndex<&'static str> {
    let mut index = AliasIndex::default();
    for name in names {
        index.insert(ObservedPath::new(&root.join(name)), name);
    }
    index
}

fn find(index: &AliasIndex<&'static str>, root: &Path, name: &str) -> Option<&'static str> {
    index.find(&ObservedPath::new(&root.join(name))).copied()
}

fn offered(index: &AliasIndex<&'static str>, root: &Path, name: &str) -> usize {
    let path = ObservedPath::new(&root.join(name));
    index.candidates(&path).count()
}

#[test]
fn only_other_names_of_the_same_file_are_offered_and_confirmed() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    for name in ["a", "b", "c"] {
        write_file(root, name, name);
    }
    hard_link(root.join("a"), root.join("a_link")).unwrap();
    let index = index_of(root, ["a", "b", "missing"]);
    assert_eq!(index.len(), 3);
    for (name, found) in [
        ("a", Some("a")),
        ("a_link", Some("a")),
        ("./b", Some("b")),
        ("c", None),
        // A missing file is owned by its spelling and by nothing else.
        ("missing", Some("missing")),
        ("./missing", None),
    ] {
        assert_eq!(find(&index, root, name), found, "{name}");
    }
    assert_eq!(offered(&index, root, "c"), 0);
    assert_eq!(offered(&index, root, "./missing"), 0);
    let missing = |name: &str| ObservedPath::new(&root.join(name)).is_missing();
    assert!(missing("./missing") && missing("a/below_a_file"));
    assert!(!missing("a"));
}

/// Names of one file that later part ways are all offered, and only the ones
/// that still name it are confirmed.
#[test]
fn a_replaced_candidate_is_refused_and_the_next_one_tried() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    write_file(root, "a", "shared");
    for name in ["b", "c"] {
        hard_link(root.join("a"), root.join(name)).unwrap();
    }
    let index = index_of(root, ["a", "b"]);
    remove_file(root.join("a")).unwrap();
    write_file(root, "a", "replacement");
    assert_eq!(find(&index, root, "c"), Some("b"));
    remove_file(root.join("b")).unwrap();
    assert_eq!(find(&index, root, "c"), None);
}

/// An observation is of one moment: a later one of the same path is new.
#[test]
fn looking_again_sees_what_replaced_the_file() {
    let root = tempfile::tempdir().unwrap();
    let a = write_file(root.path(), "a", "first");
    let staged = write_file(root.path(), "staged", "second");
    let b = root.path().join("b");
    hard_link(&staged, &b).unwrap();
    let before = ObservedPath::new(&a);
    std::fs::rename(&staged, &a).unwrap();
    let after = ObservedPath::again(before.path());
    assert_ne!(before.file, after.file);
    assert_eq!(after.file, ObservedPath::new(&b).file);
}

/// A look that failed says nothing, so the path is compared as if there were
/// no index: on either side it is still found once it can be read.
#[cfg(unix)]
#[test]
fn a_path_that_could_not_be_looked_at_is_compared_with_every_other() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let locked = root.join("locked");
    std::fs::create_dir(&locked).unwrap();
    write_file(&locked, "a", "shared");
    hard_link(locked.join("a"), root.join("b")).unwrap();
    write_file(root, "other", "other");
    let allow = |mode| {
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o000);
    let failed = ObservedPath::new(&locked.join("a"));
    if failed.file != SeenFile::Unknown {
        allow(0o700);
        return; // Root reads everything.
    }
    assert!(!failed.is_missing());
    let index = index_of(root, ["other", "locked/a"]);
    assert_eq!(offered(&index, root, "b"), 1);
    assert_eq!(find(&index, root, "b"), None);
    allow(0o700);
    assert_eq!(find(&index, root, "b"), Some("locked/a"));
    let mut index = index_of(root, ["other", "b"]);
    assert_eq!(index.find(&failed), Some(&"b"));
    index.insert(failed.clone(), "locked/a");
    assert_eq!(index.candidates(&failed).count(), 3, "each offered once");
}

#[test]
fn a_path_without_an_absolute_form_matches_only_its_own_spelling() {
    // The tests run where a file of this name is: it is not the one meant.
    assert!(Path::new("Cargo.toml").exists());
    let name = FilePath("Cargo.toml".into());
    let path = ObservedPath::again(&name);
    assert_eq!(path.file, SeenFile::Unknown);
    let mut index = AliasIndex::default();
    index.insert(path, "relative");
    assert_eq!(index.get(&name), Some(&"relative"));
    let other = FilePath("other".into());
    assert_eq!(index.find(&ObservedPath::again(&other)), None);
}
