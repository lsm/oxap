use std::env;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::Duration;

use rustix::fs::{open, Mode, OFlags};

use crate::{process, workspace::normalize};

const END_DIRECTORY_SCRIPT: &str = "__oxap_cmd=$1
__oxap_path=$2
set --
eval \"$__oxap_cmd\"
__oxap_rc=$?
set +x
{ pwd > \"$__oxap_path\"; } 2>/dev/null
exit \"$__oxap_rc\"";
const MARKER_BYTES: u64 = 4096;

#[derive(Debug)]
pub struct Shelled {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub working_directory: PathBuf,
    pub working_directory_observed: bool,
}

#[derive(Debug)]
pub enum Ran {
    Finished(Shelled),
    Moved(process::Moved),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the workspace root must be an absolute path")]
    WorkspaceRootMustBeAbsolute,
    #[error(transparent)]
    Open(io::Error),
    #[error(transparent)]
    Run(process::Error),
}

pub fn run(
    root: &Path,
    command: &str,
    timeout: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<Shelled, Error> {
    match run_with_budget(root, command, timeout, None, cancelled)? {
        Ran::Finished(shelled) => Ok(shelled),
        Ran::Moved(_) => unreachable!(),
    }
}

pub fn run_with_budget(
    root: &Path,
    command: &str,
    timeout: Duration,
    budget: Option<Duration>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Ran, Error> {
    if !root.is_absolute() {
        return Err(Error::WorkspaceRootMustBeAbsolute);
    }
    open(root, OFlags::DIRECTORY | OFlags::RDONLY, Mode::empty())
        .map_err(|errno| Error::Open(errno.into()))?;
    let start = normalize(root);
    let marker = Marker::create();
    let file = marker
        .as_ref()
        .and_then(|marker| marker.dir.join(&marker.name).to_str().map(str::to_owned));
    let argv = match &file {
        Some(file) => vec![
            "/bin/sh",
            "-c",
            END_DIRECTORY_SCRIPT,
            "/bin/sh",
            command,
            file,
        ],
        None => vec!["/bin/sh", "-c", command],
    };
    let finished = match process::run_with_budget(&argv, Some(root), timeout, budget, cancelled)
        .map_err(Error::Run)?
    {
        process::Outcome::Finished(finished) => finished,
        process::Outcome::Moved(moved) => return Ok(Ran::Moved(moved)),
    };
    let observed = match (finished.status.code(), &marker) {
        (Some(_), Some(marker)) => marker.read(),
        _ => None,
    };
    Ok(Ran::Finished(Shelled {
        status: finished.status,
        stdout: finished.stdout,
        stderr: finished.stderr,
        working_directory_observed: observed.is_some(),
        working_directory: observed.unwrap_or(start),
    }))
}

struct Marker {
    dir: PathBuf,
    name: String,
}

impl Marker {
    fn create() -> Option<Marker> {
        let base = env::var_os("TMPDIR");
        let trimmed = base.as_ref().map_or(&b"/tmp"[..], |value| {
            let bytes = value.as_bytes();
            &bytes[..bytes.len() - bytes.iter().rev().take_while(|&&c| c == b'/').count()]
        });
        let root = match trimmed.first() {
            Some(b'/') => Path::new(OsStr::from_bytes(trimmed)),
            _ => Path::new("/tmp"),
        };
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).ok()?;
        let [low, high] =
            [&bytes[..8], &bytes[8..]].map(|half| u64::from_le_bytes(half.try_into().unwrap()));
        let name = format!("oxap-cwd-{low:016x}{high:016x}");
        let dir = root.join(&name);
        DirBuilder::new().mode(0o700).create(&dir).ok()?;
        Some(Marker { dir, name })
    }

    fn read(&self) -> Option<PathBuf> {
        let mut raw = Vec::new();
        File::open(self.dir.join(&self.name))
            .ok()?
            .take(MARKER_BYTES + 1)
            .read_to_end(&mut raw)
            .ok()?;
        if raw.len() as u64 > MARKER_BYTES {
            return None;
        }
        if raw.last() == Some(&b'\n') {
            raw.pop();
        }
        (!raw.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(&raw)))
    }
}

impl Drop for Marker {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.dir.join(&self.name));
        let _ = fs::remove_dir(&self.dir);
    }
}
