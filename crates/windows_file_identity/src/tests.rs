use super::{checked, file_id, open, or_unsupported, same_file, short_identity};
use std::{fs, io};

#[test]
fn identity_distinguishes_files_with_identical_contents() {
    let root = tempfile::tempdir().unwrap();
    let left = root.path().join("left.txt");
    let right = root.path().join("right.txt");
    fs::write(&left, "same contents").unwrap();
    fs::write(&right, "same contents").unwrap();
    assert!(same_file(&left, &left).unwrap());
    assert!(!same_file(&left, &right).unwrap());
}

#[test]
fn hard_link_identity_is_rechecked_after_replacement() {
    let root = tempfile::tempdir().unwrap();
    let original = root.path().join("original");
    let alias = root.path().join("alias");
    fs::write(&original, "original").unwrap();
    fs::hard_link(&original, &alias).unwrap();
    assert!(same_file(&original, &alias).unwrap());
    assert_eq!(file_id(&original).unwrap(), file_id(&alias).unwrap());
    fs::remove_file(&original).unwrap();
    fs::write(&original, "replacement").unwrap();
    assert!(!same_file(&original, &alias).unwrap());
    assert_ne!(file_id(&original).unwrap(), file_id(&alias).unwrap());
}

#[test]
fn directory_and_unicode_paths_support_identity_queries() {
    let root = tempfile::tempdir().unwrap();
    let directory = root.path().join("notes λ 🦀");
    fs::create_dir(&directory).unwrap();
    assert!(same_file(&directory, &directory).unwrap());
    assert!(!same_file(root.path(), &directory).unwrap());
    let file = directory.join("日本語.txt");
    fs::write(&file, "text").unwrap();
    assert!(same_file(&file, &file).unwrap());
}

#[test]
fn inaccessible_identity_is_an_error_not_a_match() {
    let root = tempfile::tempdir().unwrap();
    let existing = root.path().join("existing");
    let missing = root.path().join("missing");
    fs::write(&existing, "text").unwrap();
    for (left, right) in [(&existing, &missing), (&missing, &existing)] {
        assert_eq!(
            same_file(left, right).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }
    assert!(same_file(&existing, &root.path().join("invalid\0name")).is_err());
    assert_eq!(
        file_id(&missing).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

/// Short IDs are only used where there are no long ones, such as on FAT. NTFS
/// has both, and there they have to tell the same files apart.
#[test]
fn short_identifiers_tell_files_apart_and_know_hard_links() {
    let root = tempfile::tempdir().unwrap();
    let [a, link, b] = ["a", "link", "b"].map(|name| root.path().join(name));
    fs::write(&a, "same contents").unwrap();
    fs::write(&b, "same contents").unwrap();
    fs::hard_link(&a, &link).unwrap();
    let [a, link, b] = [a, link, b].map(|path| open(&path).unwrap());
    let id = |file| short_identity(file).unwrap();
    assert_eq!(id(&a), id(&link));
    assert_ne!(id(&a), id(&b));
}

#[test]
fn empty_identifier_is_none() {
    for byte in [0, 255] {
        let error = checked(1, [byte; 16]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }
    assert!(checked(0, [1; 16]).is_ok());
}

#[test]
fn filesystem_without_identifiers_is_told_from_a_failed_look() {
    let kind = |code| or_unsupported(io::Error::from_raw_os_error(code)).kind();
    // ERROR_INVALID_FUNCTION, _NOT_SUPPORTED, _INVALID_PARAMETER, _INVALID_LEVEL
    for code in [1, 50, 87, 124] {
        assert_eq!(kind(code), io::ErrorKind::Unsupported, "{code}");
    }
    // ERROR_ACCESS_DENIED
    assert_eq!(kind(5), io::ErrorKind::PermissionDenied);
}
