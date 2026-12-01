use std::{
    fs::File,
    io::{self, ErrorKind},
    os::unix::fs::FileExt,
    path::Path,
};

use crate::{
    text::{is_binary, line_hash},
    workspace::{self, Error},
};

pub const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024;
const CHUNK: usize = 64 * 1024;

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

pub fn read(root: &Path, path: &Path, offset: u64, limit: Option<u64>) -> Result<Output, Error> {
    let file = workspace::open(root, path)?;
    let size = file.metadata()?.len();
    if offset > size {
        return Err(Error::RangeOutOfBounds);
    }
    let limit = limit.unwrap_or(MAX_FILE_BYTES).min(MAX_FILE_BYTES);
    let mut header = [0; 12];
    let header_len = read_at(&file, &mut header, 0)?;
    if let Some(media_type) = image_media_type(&header[..header_len]) {
        if size > MAX_IMAGE_BYTES {
            return Err(Error::ImageTooLarge);
        }
        let data = read_range(&file, 0, size)?;
        let content = Content::Image { media_type, data };
        return Ok(Output { size, content });
    }
    let start = line_start(&file, offset)?;
    let end = line_end(&file, size, offset + limit.min(size - offset))?;
    let first_line = line_number(&file, start)?;
    let text = read_range(&file, start, end)?;
    let decoded = match start == 0 && text.len() as u64 == size {
        true => utf16(&text)?,
        false => None,
    };
    let body = decoded.as_deref().unwrap_or(&text);
    if is_binary(body) {
        return Err(Error::BinaryFileRejected);
    }
    let content = Content::Text(format_with_line_hashes(body, first_line)?);
    Ok(Output { size, content })
}

pub fn format_with_line_hashes(content: &[u8], first_line: usize) -> Result<Vec<u8>, Error> {
    let mut lines = content.split(|&c| c == b'\n').enumerate().peekable();
    let mut out = Vec::new();
    while let Some((index, line)) = lines.next() {
        if line.is_empty() && lines.peek().is_none() {
            break;
        }
        let prefix = format!("{}:{}|", first_line + index, line_hash(line));
        if (out.len() + prefix.len() + line.len() + 1) as u64 > MAX_FILE_BYTES {
            return Err(Error::StreamTooLong);
        }
        out.extend_from_slice(prefix.as_bytes());
        out.extend_from_slice(line);
        out.push(b'\n');
    }
    Ok(out)
}

fn image_media_type(header: &[u8]) -> Option<&'static str> {
    match header {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("image/gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

fn utf16(bytes: &[u8]) -> Result<Option<Vec<u8>>, Error> {
    let decode: fn([u8; 2]) -> u16 = match bytes {
        [0xff, 0xfe, ..] => u16::from_le_bytes,
        [0xfe, 0xff, ..] => u16::from_be_bytes,
        _ => return Ok(None),
    };
    let (pairs, _) = bytes[2..].as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|&pair| decode(pair)).collect();
    let mut text = String::with_capacity(units.len());
    let mut decoded = char::decode_utf16(units).peekable();
    while let Some(next) = decoded.next() {
        let unpaired = match next {
            Ok(char) => {
                text.push(char);
                continue;
            }
            Err(error) => error.unpaired_surrogate(),
        };
        return Err(match (unpaired, decoded.peek()) {
            (0xdc00.., _) => Error::UnexpectedSecondSurrogateHalf,
            (_, None) => Error::DanglingSurrogateHalf,
            _ => Error::ExpectedSecondSurrogateHalf,
        });
    }
    Ok(Some(text.into_bytes()))
}

fn line_start(file: &File, offset: u64) -> io::Result<u64> {
    let mut buf = vec![0; CHUNK];
    let mut pos = offset;
    while pos > 0 {
        let len = pos.min(CHUNK as u64) as usize;
        let from = pos - len as u64;
        let got = read_at(file, &mut buf[..len], from)?;
        if let Some(index) = buf[..got].iter().rposition(|&c| c == b'\n') {
            return Ok(from + index as u64 + 1);
        }
        if got < len {
            break;
        }
        pos = from;
    }
    Ok(0)
}

fn line_end(file: &File, size: u64, offset: u64) -> io::Result<u64> {
    let mut buf = vec![0; CHUNK];
    let mut pos = offset;
    while pos < size {
        let len = (size - pos).min(CHUNK as u64) as usize;
        let got = read_at(file, &mut buf[..len], pos)?;
        if let Some(index) = buf[..got].iter().position(|&c| c == b'\n') {
            return Ok(pos + index as u64 + 1);
        }
        if got < len {
            break;
        }
        pos += got as u64;
    }
    Ok(size)
}

fn line_number(file: &File, offset: u64) -> io::Result<usize> {
    let mut buf = vec![0; CHUNK];
    let mut line = 1;
    let mut pos = 0;
    while pos < offset {
        let len = (offset - pos).min(CHUNK as u64) as usize;
        let got = read_at(file, &mut buf[..len], pos)?;
        line += buf[..got].iter().filter(|&&c| c == b'\n').count();
        if got < len {
            break;
        }
        pos += got as u64;
    }
    Ok(line)
}

fn read_range(file: &File, start: u64, end: u64) -> io::Result<Vec<u8>> {
    let mut data = vec![0; (end - start) as usize];
    let got = read_at(file, &mut data, start)?;
    data.truncate(got);
    Ok(data)
}

fn read_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        match file.read_at(&mut buf[got..], at + got as u64) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(got)
}
