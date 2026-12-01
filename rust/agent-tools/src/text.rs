pub fn is_binary(data: &[u8]) -> bool {
    data[..data.len().min(4096)].contains(&0)
}

pub fn line_hash(line: &[u8]) -> String {
    format!("{:016x}", crate::wyhash::hash(0, line))
}

pub fn count_lines(text: &[u8]) -> usize {
    match text.last() {
        None => 0,
        Some(last) => {
            let breaks = text.iter().filter(|&&c| c == b'\n').count();
            breaks + usize::from(*last != b'\n')
        }
    }
}
