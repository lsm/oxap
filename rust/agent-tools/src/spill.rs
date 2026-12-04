use std::fs;
use std::io;

use oxap_provider::ArtifactReference;

use crate::artifact::{ArtifactInput, ArtifactStore, Error};
use crate::text::count_lines;

const LIMIT: usize = 20 * 1024;
const DIRECTORY: &str = ".oxap/tool-artifacts";

pub(crate) fn spill(
    tool: &str,
    call_id: &str,
    output: Vec<u8>,
    store: Option<&ArtifactStore>,
) -> Result<(Vec<u8>, Option<ArtifactReference>), Error> {
    if output.len() <= LIMIT {
        return Ok((output, None));
    }
    let artifact_id = format!("{tool}:{call_id}");
    if let Some(store) = store {
        let stored = store.write(ArtifactInput {
            content: &output,
            mime_type: "text/plain",
            description: &artifact_id,
        })?;
        let summary = summarize(&output, &stored.uri, "Recover it by artifact ID.");
        let reference = ArtifactReference {
            artifact_id: stored.artifact_id,
            uri: Some(stored.uri),
            mime_type: stored.mime_type,
            byte_size: Some(stored.byte_size),
            sha256: Some(stored.sha256),
            description: stored.description,
        };
        return Ok((summary, Some(reference)));
    }
    let (reference, shown) = save_file(artifact_id, &output)?;
    let summary = summarize(
        &output,
        &shown,
        "read the rest with Shell, for example grep or sed -n on that file",
    );
    Ok((summary, Some(reference)))
}

fn save_file(artifact_id: String, output: &[u8]) -> io::Result<(ArtifactReference, String)> {
    let safe: String = artifact_id
        .bytes()
        .map(|c| match c {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' => c as char,
            _ => '_',
        })
        .collect();
    fs::create_dir_all(DIRECTORY)?;
    let path = format!("{DIRECTORY}/{safe}.txt");
    fs::write(&path, output)?;
    let shown =
        fs::canonicalize(&path).map_or_else(|_| path.clone(), |p| p.to_string_lossy().into_owned());
    let reference = ArtifactReference {
        artifact_id,
        uri: Some(path),
        byte_size: Some(output.len() as u64),
        ..ArtifactReference::default()
    };
    Ok((reference, shown))
}

fn summarize(text: &[u8], path: &str, recovery: &str) -> Vec<u8> {
    let half = LIMIT / 2;
    let head = head_end(text, half);
    let tail = tail_start(text, half).max(head);
    let omitted = &text[head..tail];
    let mut out = text[..head].to_vec();
    if head > 0 && text[head - 1] != b'\n' {
        out.push(b'\n');
    }
    out.extend_from_slice(
        format!(
            "... {} bytes, {} lines omitted. The full output ({} bytes, {} lines) is saved at {path}; {recovery} ...\n",
            omitted.len(),
            count_lines(omitted),
            text.len(),
            count_lines(text)
        )
        .as_bytes(),
    );
    out.extend_from_slice(&text[tail..]);
    out
}

fn head_end(text: &[u8], budget: usize) -> usize {
    if text.len() <= budget {
        return text.len();
    }
    text[..budget]
        .iter()
        .rposition(|&c| c == b'\n')
        .map_or(budget, |newline| newline + 1)
}

fn tail_start(text: &[u8], budget: usize) -> usize {
    if text.len() <= budget {
        return 0;
    }
    let start = text.len() - budget;
    if text[start - 1] == b'\n' {
        return start;
    }
    match text[start..].iter().position(|&c| c == b'\n') {
        Some(newline) if start + newline + 1 < text.len() => start + newline + 1,
        _ => start,
    }
}
