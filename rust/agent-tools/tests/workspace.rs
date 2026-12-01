#![cfg(unix)]

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use oxap_tools::workspace::{open, read, resolve, stat, write, Error, Kind, Stat};

fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

#[test]
fn an_absolute_path_resolves_relative_to_the_root_it_lies_under() {
    let root = Path::new("/workspace/project");
    let inside = resolve(root, Path::new("/workspace/project/dir/./file.txt")).unwrap();
    assert_eq!(inside, Path::new("dir/file.txt"));
    assert_eq!(resolve(root, root).unwrap(), Path::new(""));
    assert_eq!(
        resolve(Path::new("/"), Path::new("/tmp/root-child.txt")).unwrap(),
        Path::new("tmp/root-child.txt")
    );
}

#[test]
fn a_path_leaving_the_root_is_refused() {
    let root = Path::new("/workspace/project");
    for path in [
        "/workspace/outside.txt",
        "/workspace/project-sibling/file.txt",
        "/workspace/project/../outside.txt",
        "a/../b",
        "a\\..\\b",
    ] {
        assert!(
            matches!(
                resolve(root, Path::new(path)),
                Err(Error::PathEscapesWorkspace)
            ),
            "{path}"
        );
    }
    assert_eq!(
        resolve(root, Path::new("a/..b/c")).unwrap(),
        Path::new("a/..b/c")
    );
}

#[test]
fn a_relative_root_is_refused() {
    assert!(matches!(
        resolve(Path::new("workspace"), Path::new("a.txt")),
        Err(Error::WorkspaceRootMustBeAbsolute)
    ));
}

#[test]
fn a_written_file_reads_back_and_a_larger_one_is_refused() {
    let (_dir, root) = root();
    write(&root, Path::new("notes.txt"), b"hello\n").unwrap();
    assert_eq!(read(&root, Path::new("notes.txt"), 6).unwrap(), b"hello\n");
    assert_eq!(read(&root, &root.join("notes.txt"), 6).unwrap(), b"hello\n");
    assert!(matches!(
        read(&root, Path::new("notes.txt"), 5),
        Err(Error::TooLarge(5))
    ));
    assert_eq!(stat(&root, Path::new("notes.txt")).unwrap().len, 6);
}

#[test]
fn a_relative_path_ending_in_a_separator_or_dot_names_no_file() {
    let (_dir, root) = root();
    write(&root, Path::new("notes.txt"), b"hello\n").unwrap();
    for path in ["notes.txt/", "notes.txt/.", "notes.txt\\"] {
        assert!(
            matches!(read(&root, Path::new(path), 6), Err(Error::InvalidFilePath)),
            "{path}"
        );
        assert!(
            matches!(
                write(&root, Path::new(path), b"x"),
                Err(Error::InvalidFilePath)
            ),
            "{path}"
        );
    }
    assert_eq!(read(&root, Path::new("notes.txt"), 6).unwrap(), b"hello\n");
}

#[test]
fn stat_reports_an_entry_it_cannot_open() {
    let (_dir, root) = root();
    write(&root, Path::new("locked.txt"), b"abc").unwrap();
    std::fs::set_permissions(
        root.join("locked.txt"),
        std::fs::Permissions::from_mode(0o200),
    )
    .unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    assert_eq!(
        stat(&root, Path::new("locked.txt")).unwrap(),
        Stat {
            kind: Kind::File,
            len: 3
        }
    );
    assert_eq!(stat(&root, Path::new("sub")).unwrap().kind, Kind::Directory);
}

#[test]
fn a_written_file_is_readable_by_its_owner_only() {
    let (_dir, root) = root();
    write(&root, Path::new("secret.txt"), b"x").unwrap();
    let meta = std::fs::metadata(root.join("secret.txt")).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
}

#[test]
fn the_root_itself_and_a_directory_are_not_files() {
    let (_dir, root) = root();
    std::fs::create_dir(root.join("sub")).unwrap();
    assert!(matches!(open(&root, &root), Err(Error::InvalidFilePath)));
    assert!(matches!(open(&root, Path::new("sub")), Err(Error::Io(_))));
}

#[test]
fn a_symbolic_link_anywhere_on_the_path_is_refused() {
    let (_dir, root) = root();
    let (_outside_dir, outside) = self::root();
    std::fs::write(outside.join("secret"), b"x").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
    std::os::unix::fs::symlink(outside.join("secret"), root.join("file")).unwrap();
    assert!(matches!(
        read(&root, Path::new("link/secret"), 16),
        Err(Error::PathEscapesWorkspace)
    ));
    assert!(matches!(
        read(&root, Path::new("file"), 16),
        Err(Error::PathEscapesWorkspace)
    ));
    assert!(matches!(
        write(&root, Path::new("link/new"), b"y"),
        Err(Error::PathEscapesWorkspace)
    ));
    assert!(!outside.join("new").exists());
    for path in ["file", "link/secret"] {
        assert!(
            matches!(
                stat(&root, Path::new(path)),
                Err(Error::PathEscapesWorkspace)
            ),
            "{path}"
        );
    }
}
