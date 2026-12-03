use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

const INDEX: &str = "index.json";
const INDEX_TMP: &str = "index.json.tmp";
const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid artifact index")]
    InvalidIndex,
    #[error(transparent)]
    Io(#[from] io::Error),
}

#[derive(Clone, Copy)]
pub struct ArtifactInput<'a> {
    pub content: &'a [u8],
    pub mime_type: &'a str,
    pub description: &'a str,
}

impl<'a> ArtifactInput<'a> {
    pub fn new(content: &'a [u8]) -> Self {
        Self {
            content,
            mime_type: "application/octet-stream",
            description: "",
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ArtifactReference {
    pub artifact_id: String,
    pub uri: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    pub byte_size: u64,
    pub sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    artifact_id: String,
    mime_type: String,
    byte_size: u64,
    sha256: String,
    created_at_ms: i64,
    last_accessed_ms: i64,
    #[serde(
        default,
        deserialize_with = "description",
        skip_serializing_if = "String::is_empty"
    )]
    description: String,
}

#[derive(Deserialize)]
struct IndexRow {
    #[serde(flatten)]
    entry: Entry,
}

pub struct ArtifactStore {
    root: PathBuf,
    entries: Mutex<Vec<Entry>>,
}

impl ArtifactStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, Error> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        let entries = load_index(&root.join(INDEX))?;
        Ok(Self {
            root,
            entries: Mutex::new(entries),
        })
    }

    pub fn write(&self, input: ArtifactInput<'_>) -> Result<ArtifactReference, Error> {
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| io::Error::other("artifact store lock poisoned"))?;
        let artifact_id = format!("{:x}", Sha256::digest(input.content));
        let now = now_millis();
        let blob = self.root.join(&artifact_id);
        let had_valid_blob = read_bounded(&blob, input.content.len() as u64 + 1)?
            .is_some_and(|bytes| bytes == input.content);
        if !had_valid_blob {
            open_private(&blob, false)?.write_all(input.content)?;
        }

        let existing = entries
            .iter()
            .position(|entry| entry.artifact_id == artifact_id);
        let index = existing.unwrap_or(entries.len());
        let mut entry = Entry {
            sha256: artifact_id.clone(),
            artifact_id,
            byte_size: input.content.len() as u64,
            mime_type: input.mime_type.into(),
            description: input.description.into(),
            created_at_ms: now,
            last_accessed_ms: now,
        };
        let previous = if existing.is_some() {
            entry.created_at_ms = entries[index].created_at_ms;
            entry.byte_size = entries[index].byte_size;
            Some(std::mem::replace(&mut entries[index], entry))
        } else {
            entries.push(entry);
            None
        };

        if let Err(error) = persist_index(&self.root, &entries) {
            if let Some(previous) = previous {
                entries[index] = previous;
            } else {
                entries.pop();
            }
            if !had_valid_blob {
                remove_if_present(&blob)?;
            }
            return Err(error.into());
        }

        let entry = &entries[index];
        Ok(ArtifactReference {
            artifact_id: entry.artifact_id.clone(),
            uri: format!("makai-artifact://{}", entry.artifact_id),
            byte_size: entry.byte_size,
            sha256: entry.sha256.clone(),
            mime_type: (!entry.mime_type.is_empty()).then(|| entry.mime_type.clone()),
            description: (!entry.description.is_empty()).then(|| entry.description.clone()),
        })
    }
}

fn load_index(path: &Path) -> Result<Vec<Entry>, Error> {
    let Some(data) = read_bounded(path, MAX_INDEX_BYTES + 1)? else {
        return Ok(Vec::new());
    };
    if data.len() as u64 > MAX_INDEX_BYTES {
        return Err(Error::InvalidIndex);
    }
    let rows: Vec<IndexRow> = serde_json::from_slice(&data).map_err(|_| Error::InvalidIndex)?;
    let entries: Vec<_> = rows.into_iter().map(|row| row.entry).collect();
    let mut ids = HashSet::new();
    for entry in &entries {
        if entry.artifact_id.len() != 64
            || !entry
                .artifact_id
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            || entry.sha256 != entry.artifact_id
            || entry.byte_size > i64::MAX as u64
            || !ids.insert(&entry.artifact_id)
        {
            return Err(Error::InvalidIndex);
        }
    }
    Ok(entries)
}

fn description<'de, D: Deserializer<'de>>(decoder: D) -> Result<String, D::Error> {
    Ok(match serde_json::Value::deserialize(decoder)? {
        serde_json::Value::String(value) => value,
        _ => String::new(),
    })
}

fn persist_index(root: &Path, entries: &[Entry]) -> io::Result<()> {
    let bytes = serde_json::to_vec(entries).map_err(io::Error::other)?;
    let temp = root.join(INDEX_TMP);
    remove_if_present(&temp)?;
    let mut file = open_private(&temp, true)?;
    let result = file
        .write_all(&bytes)
        .and_then(|()| fs::rename(&temp, root.join(INDEX)));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn open_private(path: &Path, exclusive: bool) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create(true)
        .create_new(exclusive)
        .truncate(!exclusive)
        .mode(0o600)
        .open(path)
}

fn read_bounded(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
    match File::open(path) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(limit).read_to_end(&mut bytes)?;
            Ok(Some(bytes))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn now_millis() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_millis() as i64,
        Err(error) => -(error.duration().as_millis() as i64),
    }
}
