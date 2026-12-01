use std::path::Path;

use crate::workspace::{self, Error};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub written_bytes: usize,
    pub text: String,
}

pub fn write(root: &Path, path: &Path, content: &[u8], compact: bool) -> Result<Output, Error> {
    workspace::write(root, path, content)?;
    let (written_bytes, path) = (content.len(), path.display());
    let text = match compact {
        true => format!("ok {written_bytes} {path}"),
        false => format!("wrote {written_bytes} bytes to {path}"),
    };
    Ok(Output {
        written_bytes,
        text,
    })
}
