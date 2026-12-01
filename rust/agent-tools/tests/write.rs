#![cfg(unix)]

use std::{
    io::ErrorKind,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
};

use oxap_tools::{
    workspace::{self, Error},
    write::{write, Output},
};

fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

#[test]
fn a_write_reports_the_bytes_and_path_and_the_file_holds_exactly_the_content() {
    let (_dir, root) = root();
    let got = write(&root, Path::new("a.txt"), b"hello", false).unwrap();
    assert_eq!(
        got,
        Output {
            written_bytes: 5,
            text: "wrote 5 bytes to a.txt".into()
        }
    );
    assert_eq!(
        workspace::read(&root, Path::new("a.txt"), 64).unwrap(),
        b"hello"
    );
    let mode = std::fs::metadata(root.join("a.txt"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn compact_output_is_ok_then_the_byte_count_then_the_path() {
    let (_dir, root) = root();
    let got = write(&root, Path::new("a.txt"), b"hello", true).unwrap();
    assert_eq!(got.text, "ok 5 a.txt");
    assert_eq!(got.written_bytes, 5);
}

#[test]
fn a_shorter_write_replaces_the_whole_file_and_an_absolute_path_is_reported_as_given() {
    let (_dir, root) = root();
    let path = root.join("a.txt");
    write(&root, &path, b"a longer first version", false).unwrap();
    let got = write(&root, &path, b"short", true).unwrap();
    assert_eq!(got.text, format!("ok 5 {}", path.display()));
    assert_eq!(workspace::read(&root, &path, 64).unwrap(), b"short");
}

#[test]
fn escaping_linked_and_parentless_writes_are_refused_and_create_nothing() {
    let (_dir, root) = root();
    let outside = PathBuf::from(format!("{}.outside", root.display()));
    let escape = write(&root, &outside, b"nope", false);
    assert!(
        matches!(escape, Err(Error::PathEscapesWorkspace)),
        "{escape:?}"
    );
    assert!(!outside.exists());
    let traversal = write(&root, Path::new("../outside.txt"), b"nope", false);
    assert!(
        matches!(traversal, Err(Error::PathEscapesWorkspace)),
        "{traversal:?}"
    );
    let target = tempfile::tempdir().unwrap();
    symlink(target.path(), root.join("link")).unwrap();
    let linked = write(&root, Path::new("link/a.txt"), b"nope", false);
    assert!(
        matches!(linked, Err(Error::PathEscapesWorkspace)),
        "{linked:?}"
    );
    assert!(!target.path().join("a.txt").exists());
    let parentless = write(&root, Path::new("missing/a.txt"), b"nope", false);
    assert!(
        matches!(&parentless, Err(Error::Io(err)) if err.kind() == ErrorKind::NotFound),
        "{parentless:?}"
    );
}
