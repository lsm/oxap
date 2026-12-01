use std::path::Path;

use crate::workspace::Error;

pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Text(Vec<u8>),
    Image {
        media_type: &'static str,
        data: Vec<u8>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub size: u64,
    pub content: Content,
}

pub fn read(
    _root: &Path,
    _path: &Path,
    _offset: u64,
    _limit: Option<u64>,
) -> Result<Output, Error> {
    Err(Error::InvalidFilePath)
}

pub fn format_with_line_hashes(_content: &[u8], _first_line: usize) -> Result<Vec<u8>, Error> {
    Err(Error::InvalidFilePath)
}
