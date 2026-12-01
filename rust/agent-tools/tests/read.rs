#![cfg(unix)]

use std::path::{Path, PathBuf};

use oxap_tools::{
    read::{format_with_line_hashes, read, Content, MAX_FILE_BYTES},
    text::line_hash,
    workspace::{write, Error},
};

fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

fn hashed(first: usize, lines: &[&str]) -> Vec<u8> {
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        let hash = line_hash(line.as_bytes());
        out.push_str(&format!("{}:{hash}|{line}\n", first + index));
    }
    out.into_bytes()
}

fn text(content: Content) -> Vec<u8> {
    match content {
        Content::Text(bytes) => bytes,
        Content::Image { .. } => panic!("expected text"),
    }
}

#[test]
fn a_written_file_reads_back_with_a_hash_per_line() {
    let (_dir, root) = root();
    write(&root, Path::new("a.txt"), b"hello\nworld").unwrap();
    let got = read(&root, Path::new("a.txt"), 0, None).unwrap();
    assert_eq!(got.size, 11);
    assert_eq!(text(got.content), hashed(1, &["hello", "world"]));
}

#[test]
fn a_ranged_read_widens_to_whole_lines_and_numbers_them_from_the_file_start() {
    let (_dir, root) = root();
    write(&root, Path::new("lines.txt"), b"alpha\nbravo\ncharlie\n").unwrap();
    let got = read(&root, Path::new("lines.txt"), 8, Some(2)).unwrap();
    assert_eq!(text(got.content), hashed(2, &["bravo"]));
    let tail = read(&root, Path::new("lines.txt"), 20, None).unwrap();
    assert_eq!(text(tail.content), b"");
}

#[test]
fn a_range_past_the_read_cap_is_read_without_the_bytes_before_it() {
    let (_dir, root) = root();
    let prefix = MAX_FILE_BYTES as usize + 4096;
    let mut big: Vec<u8> = (0..prefix)
        .map(|i| if i % 4096 == 4095 { b'\n' } else { b'a' })
        .collect();
    big.extend_from_slice(b"range\n");
    write(&root, Path::new("big.txt"), &big).unwrap();
    let got = read(&root, Path::new("big.txt"), prefix as u64, Some(5)).unwrap();
    assert_eq!(text(got.content), hashed(prefix / 4096 + 1, &["range"]));
}

#[test]
fn output_longer_than_the_read_cap_is_refused() {
    let (_dir, root) = root();
    let lines = MAX_FILE_BYTES as usize / 20 + 1;
    write(&root, Path::new("tiny.txt"), &b"x\n".repeat(lines)).unwrap();
    let tiny = read(&root, Path::new("tiny.txt"), 0, None);
    assert!(matches!(tiny, Err(Error::StreamTooLong)), "{tiny:?}");
    let big = vec![b'a'; MAX_FILE_BYTES as usize + 1024];
    write(&root, Path::new("big.txt"), &big).unwrap();
    let clamped = read(&root, Path::new("big.txt"), 0, Some(big.len() as u64));
    assert!(matches!(clamped, Err(Error::StreamTooLong)), "{clamped:?}");
}

#[test]
fn missing_binary_out_of_range_and_escaping_reads_are_refused() {
    let (_dir, root) = root();
    let missing = read(&root, Path::new("missing.txt"), 0, None);
    assert!(
        matches!(&missing, Err(Error::Io(err)) if err.kind() == std::io::ErrorKind::NotFound),
        "{missing:?}"
    );
    write(&root, Path::new("bin.dat"), b"a\0b").unwrap();
    let binary = read(&root, Path::new("bin.dat"), 0, None);
    assert!(
        matches!(binary, Err(Error::BinaryFileRejected)),
        "{binary:?}"
    );
    let past = read(&root, Path::new("bin.dat"), 4, None);
    assert!(matches!(past, Err(Error::RangeOutOfBounds)), "{past:?}");
    let outside = PathBuf::from(format!("{}.outside", root.display()));
    let escape = read(&root, &outside, 0, None);
    assert!(
        matches!(escape, Err(Error::PathEscapesWorkspace)),
        "{escape:?}"
    );
}

#[test]
fn an_image_is_returned_whole_and_utf16_with_a_byte_order_mark_is_decoded() {
    let (_dir, root) = root();
    let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR";
    write(&root, Path::new("pic.png"), png).unwrap();
    let image = read(&root, Path::new("pic.png"), 0, None).unwrap();
    assert_eq!(
        image.content,
        Content::Image {
            media_type: "image/png",
            data: png.to_vec()
        }
    );
    write(&root, Path::new("riff.webp"), b"RIFF\0\0\0\0WEBPVP8 ").unwrap();
    let webp = read(&root, Path::new("riff.webp"), 0, None).unwrap();
    assert!(matches!(
        webp.content,
        Content::Image {
            media_type: "image/webp",
            ..
        }
    ));
    write(&root, Path::new("little.txt"), b"\xff\xfeh\0i\0\n\0").unwrap();
    write(&root, Path::new("big.txt"), b"\xfe\xff\0h\0i\0\n").unwrap();
    for name in ["little.txt", "big.txt"] {
        let got = read(&root, Path::new(name), 0, None).unwrap();
        assert_eq!(text(got.content), hashed(1, &["hi"]), "{name}");
    }
}

#[test]
fn an_image_over_five_megabytes_is_refused() {
    let (_dir, root) = root();
    let mut gif = b"GIF89a".to_vec();
    gif.resize(5 * 1024 * 1024 + 1, 0);
    write(&root, Path::new("big.gif"), &gif).unwrap();
    let got = read(&root, Path::new("big.gif"), 0, None);
    assert!(matches!(got, Err(Error::ImageTooLarge)), "{got:?}");
}

#[test]
fn line_hashing_drops_only_the_empty_piece_after_a_final_newline() {
    assert_eq!(format_with_line_hashes(b"", 1).unwrap(), b"");
    assert_eq!(format_with_line_hashes(b"\n", 1).unwrap(), hashed(1, &[""]));
    assert_eq!(
        format_with_line_hashes(b"a\n\nb", 7).unwrap(),
        hashed(7, &["a", "", "b"])
    );
}
