use crate::{text::line_hash, workspace::Error};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edited {
    pub data: Vec<u8>,
    pub replacements: usize,
}

pub fn find_replace(input: &[u8], find: &[u8], replace: &[u8]) -> Result<Edited, Error> {
    if find.is_empty() {
        return Err(Error::EmptyFind);
    }
    let (mut data, mut rest, mut replacements) = (Vec::new(), input, 0);
    while let Some(at) = rest.windows(find.len()).position(|window| window == find) {
        data.extend_from_slice(&rest[..at]);
        data.extend_from_slice(replace);
        rest = &rest[at + find.len()..];
        replacements += 1;
    }
    if replacements == 0 {
        return Err(Error::FindNotFound);
    }
    data.extend_from_slice(rest);
    Ok(Edited { data, replacements })
}

pub fn line_range(input: &[u8], start: usize, end: usize, content: &[u8]) -> Result<Edited, Error> {
    if start == 0 || (end != 0 && end < start - 1) {
        return Err(Error::InvalidLineRange);
    }
    let from = line_start(input, start)?;
    let to = match end < start {
        true => from,
        false => line_end(input, end)?,
    };
    let mut data = input[..from].to_vec();
    data.extend_from_slice(content);
    if content.last().is_some_and(|&c| c != b'\n') && to < input.len() {
        data.push(b'\n');
    }
    data.extend_from_slice(&input[to..]);
    let replacements = usize::from(to > from);
    Ok(Edited { data, replacements })
}

pub fn check_line_hash(input: &[u8], line: usize, expected: &str) -> Result<(), Error> {
    let current = get_line(input, line).ok_or(Error::LineOutOfBounds)?;
    match line_hash(current) == expected {
        true => Ok(()),
        false => Err(Error::StaleHash),
    }
}

pub fn hash_replace(
    input: &[u8],
    line: usize,
    expected: &str,
    content: &[u8],
) -> Result<Edited, Error> {
    check_line_hash(input, line, expected)?;
    line_range(input, line, line, content)
}

pub fn hash_range_replace(
    input: &[u8],
    (start, end): (usize, usize),
    (start_hash, end_hash): (&str, &str),
    content: &[u8],
) -> Result<Edited, Error> {
    if end < start {
        return Err(Error::InvalidLineRange);
    }
    let first = get_line(input, start).ok_or(Error::LineOutOfBounds)?;
    let last = get_line(input, end).ok_or(Error::LineOutOfBounds)?;
    if line_hash(first) != start_hash || line_hash(last) != end_hash {
        return Err(Error::StaleHash);
    }
    line_range(input, start, end, content)
}

fn get_line(input: &[u8], line: usize) -> Option<&[u8]> {
    input.split(|&c| c == b'\n').nth(line.checked_sub(1)?)
}

fn line_start(input: &[u8], line: usize) -> Result<usize, Error> {
    match line {
        1 => Ok(0),
        _ => after_break(input, line - 2),
    }
}

fn line_end(input: &[u8], line: usize) -> Result<usize, Error> {
    after_break(input, line - 1)
}

fn after_break(input: &[u8], index: usize) -> Result<usize, Error> {
    let mut breaks = input.iter().enumerate().filter(|(_, &c)| c == b'\n');
    match breaks.nth(index) {
        Some((at, _)) => Ok(at + 1),
        None if input.iter().filter(|&&c| c == b'\n').count() == index => Ok(input.len()),
        None => Err(Error::LineOutOfBounds),
    }
}
