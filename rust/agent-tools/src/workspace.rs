use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read, Write},
    os::fd::OwnedFd,
    path::{Component, Path, PathBuf},
};

use rustix::{
    fs::{openat, statat, AtFlags, FileType, Mode, OFlags, CWD},
    io::Errno,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the workspace root must be an absolute path")]
    WorkspaceRootMustBeAbsolute,
    #[error("the path escapes the workspace")]
    PathEscapesWorkspace,
    #[error("the path names no file")]
    InvalidFilePath,
    #[error("the file is larger than {0} bytes")]
    TooLarge(u64),
    #[error("the offset lies past the end of the file")]
    RangeOutOfBounds,
    #[error("the file is binary")]
    BinaryFileRejected,
    #[error("the output would exceed the read cap")]
    StreamTooLong,
    #[error("the image is larger than five megabytes")]
    ImageTooLarge,
    #[error("the UTF-16 text ends inside a surrogate pair")]
    DanglingSurrogateHalf,
    #[error("a UTF-16 high surrogate is not followed by a low one")]
    ExpectedSecondSurrogateHalf,
    #[error("a UTF-16 low surrogate has no high one before it")]
    UnexpectedSecondSurrogateHalf,
    #[error("the text to find is empty")]
    EmptyFind,
    #[error("the text to find is not in the file")]
    FindNotFound,
    #[error("the line range is invalid")]
    InvalidLineRange,
    #[error("the line lies past the end of the file")]
    LineOutOfBounds,
    #[error("the line no longer has the hash given")]
    StaleHash,
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub kind: Kind,
    pub len: u64,
}

pub fn resolve(root: &Path, path: &Path) -> Result<PathBuf, Error> {
    if !root.is_absolute() {
        return Err(Error::WorkspaceRootMustBeAbsolute);
    }
    if !path.is_absolute() {
        if parts(path).any(|part| part == b"..") {
            return Err(Error::PathEscapesWorkspace);
        }
        return Ok(path.to_path_buf());
    }
    normalize(path)
        .strip_prefix(normalize(root))
        .map(Path::to_path_buf)
        .map_err(|_| Error::PathEscapesWorkspace)
}

pub fn open(root: &Path, path: &Path) -> Result<File, Error> {
    let file = beneath(root, path, OFlags::RDONLY, Mode::empty())?;
    if file.metadata()?.is_dir() {
        return Err(io::Error::from(Errno::ISDIR).into());
    }
    Ok(file)
}

pub fn read(root: &Path, path: &Path, max_bytes: u64) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();
    open(root, path)?
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut data)?;
    if data.len() as u64 > max_bytes {
        return Err(Error::TooLarge(max_bytes));
    }
    Ok(data)
}

pub fn write(root: &Path, path: &Path, data: &[u8]) -> Result<(), Error> {
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::TRUNC;
    beneath(root, path, flags, Mode::from_raw_mode(0o600))?.write_all(data)?;
    Ok(())
}

pub fn stat(root: &Path, path: &Path) -> Result<Stat, Error> {
    let (dir, last) = parent(root, path)?;
    let st = statat(&dir, &last, AtFlags::SYMLINK_NOFOLLOW).map_err(io::Error::from)?;
    let kind = match FileType::from_raw_mode(st.st_mode) {
        FileType::Symlink => return Err(Error::PathEscapesWorkspace),
        FileType::RegularFile => Kind::File,
        FileType::Directory => Kind::Directory,
        _ => Kind::Other,
    };
    let len = u64::try_from(st.st_size).unwrap_or(0);
    Ok(Stat { kind, len })
}

fn beneath(root: &Path, path: &Path, flags: OFlags, mode: Mode) -> Result<File, Error> {
    let (dir, last) = parent(root, path)?;
    let file = openat(
        &dir,
        &last,
        flags | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        mode,
    )
    .map_err(|err| refused(&dir, &last, err))?;
    Ok(File::from(file))
}

fn parent(root: &Path, path: &Path) -> Result<(OwnedFd, OsString), Error> {
    let raw = path.as_os_str().as_encoded_bytes();
    let trailing = raw.ends_with(b"/")
        || raw.ends_with(b"\\")
        || parts(path).last().is_some_and(|part| part == b".");
    if !path.is_absolute() && trailing {
        return Err(Error::InvalidFilePath);
    }
    let relative = resolve(root, path)?;
    let parts: Vec<_> = relative
        .components()
        .filter(|part| matches!(part, Component::Normal(_)))
        .collect();
    let (last, dirs) = parts.split_last().ok_or(Error::InvalidFilePath)?;
    let walk = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let mut dir = openat(CWD, root, walk, Mode::empty()).map_err(io::Error::from)?;
    for part in dirs {
        dir = openat(
            &dir,
            part.as_os_str(),
            walk | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .map_err(|err| refused(&dir, part.as_os_str(), err))?;
    }
    Ok((dir, last.as_os_str().to_os_string()))
}

fn refused(dir: &OwnedFd, name: &OsStr, err: Errno) -> Error {
    let link = statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)
        .is_ok_and(|st| FileType::from_raw_mode(st.st_mode) == FileType::Symlink);
    if link {
        Error::PathEscapesWorkspace
    } else {
        Error::Io(err.into())
    }
}

fn parts(path: &Path) -> impl Iterator<Item = &[u8]> {
    path.as_os_str()
        .as_encoded_bytes()
        .split(|&c| c == b'/' || c == b'\\')
        .filter(|part| !part.is_empty())
}

pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}
