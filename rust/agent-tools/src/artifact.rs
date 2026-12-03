use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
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
    #[error("artifact not found")]
    ArtifactNotFound,
    #[error("artifact corrupt")]
    ArtifactCorrupt,
    #[error("artifact too large")]
    ArtifactTooLarge,
    #[error("artifact store size overflow")]
    SizeOverflow,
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

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct StoredArtifact {
    pub artifact_id: String,
    pub mime_type: String,
    pub byte_size: u64,
    pub sha256: String,
    pub created_at_ms: i64,
    pub last_accessed_ms: i64,
    #[serde(
        default,
        deserialize_with = "description",
        skip_serializing_if = "String::is_empty"
    )]
    pub description: String,
}

impl StoredArtifact {
    fn reference(&self) -> ArtifactReference {
        ArtifactReference {
            artifact_id: self.artifact_id.clone(),
            uri: format!("makai-artifact://{}", self.artifact_id),
            byte_size: self.byte_size,
            sha256: self.sha256.clone(),
            mime_type: (!self.mime_type.is_empty()).then(|| self.mime_type.clone()),
            description: (!self.description.is_empty()).then(|| self.description.clone()),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct ListFilter<'a> {
    pub mime_type: Option<&'a str>,
    pub artifact_id_prefix: Option<&'a str>,
}

#[derive(Clone, Copy, Default)]
pub struct EvictionPolicy {
    pub max_total_bytes: Option<u64>,
    pub older_than_ms: Option<i64>,
    pub now_ms: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct ReadResult {
    pub content: Vec<u8>,
    pub reference: ArtifactReference,
}

#[derive(Deserialize)]
struct IndexRow {
    #[serde(flatten)]
    entry: StoredArtifact,
}

pub struct ArtifactStore {
    root: PathBuf,
    entries: Mutex<Vec<StoredArtifact>>,
    max_total_bytes: Option<u64>,
}

impl ArtifactStore {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, Error> {
        Self::open_with_limit(root, None)
    }

    pub fn open_with_limit(
        root: impl AsRef<Path>,
        max_total_bytes: Option<u64>,
    ) -> Result<Self, Error> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        let mut entries = load_index(&root.join(INDEX))?;
        if let Some(limit) = max_total_bytes {
            evict_entries(&root, &mut entries, size_policy(limit))?;
        }
        Ok(Self {
            root,
            entries: Mutex::new(entries),
            max_total_bytes,
        })
    }

    pub fn open_default(max_total_bytes: Option<u64>) -> Result<Self, Error> {
        let home = std::env::var_os("HOME")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is unset"))?;
        Self::open_with_limit(
            PathBuf::from(home).join(".oxap").join("artifacts"),
            max_total_bytes,
        )
    }

    pub fn open_in_place(max_total_bytes: Option<u64>) -> Result<Self, Error> {
        Self::open_with_limit(".", max_total_bytes)
    }

    pub fn write(&self, input: ArtifactInput<'_>) -> Result<ArtifactReference, Error> {
        let mut entries = self.lock_entries()?;
        if self
            .max_total_bytes
            .is_some_and(|limit| input.content.len() as u64 > limit)
        {
            return Err(Error::ArtifactTooLarge);
        }

        let artifact_id = sha256_hex(input.content);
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
        let mut entry = StoredArtifact {
            sha256: artifact_id.clone(),
            artifact_id: artifact_id.clone(),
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

        if let Err(error) = persist_index(&self.root, entries.as_slice()) {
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

        if let Some(limit) = self.max_total_bytes {
            evict_entries(&self.root, &mut entries, size_policy(limit))?;
            return entries
                .iter()
                .find(|entry| entry.artifact_id == artifact_id)
                .map(StoredArtifact::reference)
                .ok_or(Error::ArtifactNotFound);
        }
        Ok(entries[index].reference())
    }

    pub fn read(&self, artifact_id: &str) -> Result<ReadResult, Error> {
        let mut entries = self.lock_entries()?;
        let entry = entries
            .iter_mut()
            .find(|entry| entry.artifact_id == artifact_id)
            .ok_or(Error::ArtifactNotFound)?;
        let limit = usize::try_from(entry.byte_size)
            .ok()
            .and_then(|size| size.checked_add(1))
            .ok_or_else(|| io::Error::from(io::ErrorKind::FileTooLarge))?;
        let content = read_bounded(&self.root.join(artifact_id), limit as u64)?
            .ok_or(Error::ArtifactNotFound)?;
        if content.len() as u64 != entry.byte_size || sha256_hex(&content) != artifact_id {
            return Err(Error::ArtifactCorrupt);
        }

        let reference = entry.reference();
        entry.last_accessed_ms = now_millis();
        let _ = persist_index(&self.root, entries.as_slice());
        Ok(ReadResult { content, reference })
    }

    pub fn list(&self, filter: ListFilter<'_>) -> Result<Vec<StoredArtifact>, Error> {
        let entries = self.lock_entries()?;
        Ok(entries
            .iter()
            .filter(|entry| {
                filter.mime_type.is_none_or(|mime| entry.mime_type == mime)
                    && filter
                        .artifact_id_prefix
                        .is_none_or(|prefix| entry.artifact_id.starts_with(prefix))
            })
            .cloned()
            .collect())
    }

    pub fn evict(&self, policy: EvictionPolicy) -> Result<(), Error> {
        let mut entries = self.lock_entries()?;
        evict_entries(&self.root, &mut entries, policy)
    }

    fn lock_entries(&self) -> io::Result<MutexGuard<'_, Vec<StoredArtifact>>> {
        self.entries
            .lock()
            .map_err(|_| io::Error::other("artifact store lock poisoned"))
    }
}

fn size_policy(limit: u64) -> EvictionPolicy {
    EvictionPolicy {
        max_total_bytes: Some(limit),
        ..EvictionPolicy::default()
    }
}

fn evict_entries(
    root: &Path,
    entries: &mut Vec<StoredArtifact>,
    policy: EvictionPolicy,
) -> Result<(), Error> {
    let now = policy.now_ms.unwrap_or_else(now_millis);
    let mut remove: Vec<_> = entries
        .iter()
        .map(|entry| {
            policy
                .older_than_ms
                .is_some_and(|age| is_older_than(entry.last_accessed_ms, now, age))
        })
        .collect();

    if let Some(limit) = policy.max_total_bytes {
        let mut survivors: Vec<_> = (0..entries.len()).filter(|&index| !remove[index]).collect();
        let mut total = survivors.iter().try_fold(0u64, |total, &index| {
            total
                .checked_add(entries[index].byte_size)
                .ok_or(Error::SizeOverflow)
        })?;

        if total > limit {
            survivors.sort_unstable_by_key(|&index| (entries[index].last_accessed_ms, index));
            for index in survivors {
                if total <= limit {
                    break;
                }
                total -= entries[index].byte_size;
                remove[index] = true;
            }
        }
    }

    if !remove.contains(&true) {
        return Ok(());
    }

    let mut kept = Vec::new();
    let mut deleted = Vec::new();
    for (entry, &remove) in entries.iter().zip(&remove) {
        if remove {
            deleted.push(root.join(&entry.artifact_id));
        } else {
            kept.push(entry);
        }
    }
    persist_index(root, &kept)?;

    let mut flags = remove.into_iter();
    entries.retain(|_| flags.next() == Some(false));
    for path in deleted.into_iter().rev() {
        remove_if_present(&path)?;
    }
    Ok(())
}

fn is_older_than(accessed: i64, now: i64, age: i64) -> bool {
    age >= 0
        && accessed <= now
        && now
            .checked_sub(age)
            .is_none_or(|threshold| accessed < threshold)
}

fn sha256_hex(content: &[u8]) -> String {
    format!("{:x}", Sha256::digest(content))
}

fn load_index(path: &Path) -> Result<Vec<StoredArtifact>, Error> {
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

fn persist_index(root: &Path, entries: &(impl Serialize + ?Sized)) -> io::Result<()> {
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
