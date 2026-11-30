use std::{
    fs::{File, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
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
    #[error(transparent)]
    Io(#[from] io::Error),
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
    let file = File::open(guarded(root, path)?)?;
    if file.metadata()?.is_dir() {
        return Err(io::Error::from(io::ErrorKind::IsADirectory).into());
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
    OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(guarded(root, path)?)?
        .write_all(data)?;
    Ok(())
}

pub fn stat(root: &Path, path: &Path) -> Result<Metadata, Error> {
    Ok(guarded(root, path)?.symlink_metadata()?)
}

fn guarded(root: &Path, path: &Path) -> Result<PathBuf, Error> {
    let relative = resolve(root, path)?;
    let mut full = root.to_path_buf();
    let mut any = false;
    for part in relative.components() {
        any = true;
        full.push(part);
        match full.symlink_metadata() {
            Ok(meta) if meta.file_type().is_symlink() => return Err(Error::PathEscapesWorkspace),
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
    }
    if !any {
        return Err(Error::InvalidFilePath);
    }
    Ok(full)
}

fn parts(path: &Path) -> impl Iterator<Item = &[u8]> {
    path.as_os_str()
        .as_encoded_bytes()
        .split(|&c| c == b'/' || c == b'\\')
        .filter(|part| !part.is_empty())
}

fn normalize(path: &Path) -> PathBuf {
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
