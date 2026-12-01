use std::path::Path;

use crate::workspace::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub written_bytes: usize,
    pub text: String,
}

pub fn write(_root: &Path, _path: &Path, _content: &[u8], _compact: bool) -> Result<Output, Error> {
    Err(Error::InvalidFilePath)
}
