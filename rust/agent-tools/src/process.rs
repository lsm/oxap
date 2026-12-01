use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;

pub const OUTPUT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub struct Finished {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the command was cancelled")]
    Cancelled,
    #[error("the command ran past its timeout")]
    Timeout,
    #[error("the command wrote more than {OUTPUT_BYTES} bytes to one stream")]
    StreamTooLong,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub fn run(
    _argv: &[&str],
    _cwd: Option<&Path>,
    _timeout: Duration,
    _cancelled: &dyn Fn() -> bool,
) -> Result<Finished, Error> {
    Err(Error::Timeout)
}
