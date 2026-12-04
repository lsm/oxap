use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use crate::{parse_model_listing, DiscoveredModel};

pub const LISTING_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
pub const MAX_LISTING_BYTES: usize = 2 * 1024 * 1024;
const KEY_REFUSAL_MARKER: &str = "key";

static TEMPORARY_SUFFIX: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListingCache {
    pub dir: Option<PathBuf>,
}

pub fn home_listing_cache(home: &Path) -> ListingCache {
    ListingCache {
        dir: Some(home.join(".oxap").join("model_catalog")),
    }
}

impl ListingCache {
    fn path(&self, name: &str) -> Option<PathBuf> {
        self.dir.as_ref().map(|dir| dir.join(name))
    }

    pub fn fresh(&self, name: &str, max_age: Duration) -> bool {
        let Some(modified) = self
            .path(name)
            .and_then(|path| fs::metadata(path).ok())
            .and_then(|info| info.modified().ok())
        else {
            return false;
        };
        SystemTime::now()
            .duration_since(modified)
            .map_or(true, |age| age <= max_age)
    }

    pub fn load(&self, name: &str, max_age: Option<Duration>) -> Option<Vec<DiscoveredModel>> {
        if max_age.is_some_and(|max_age| !self.fresh(name, max_age)) {
            return None;
        }
        parse_model_listing(&self.read(name, MAX_LISTING_BYTES)?)
            .ok()
            .filter(|models| !models.is_empty())
    }

    pub(crate) fn read(&self, name: &str, limit: usize) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        File::open(self.path(name)?)
            .ok()?
            .take(limit as u64 + 1)
            .read_to_end(&mut data)
            .ok()?;
        (data.len() <= limit).then_some(data)
    }

    pub fn save(&self, name: &str, body: &[u8]) {
        self.write(name, body);
    }

    pub(crate) fn write(&self, name: &str, body: &[u8]) -> bool {
        let (Some(dir), Some(path)) = (self.dir.as_ref(), self.path(name)) else {
            return false;
        };
        if create_private_dir(dir).is_err() {
            return false;
        }
        let suffix = TEMPORARY_SUFFIX.fetch_add(1, Ordering::Relaxed);
        let temporary = dir.join(format!("{name}.tmp.{}.{suffix}", std::process::id()));
        let written = private_file(&temporary, true).and_then(|mut file| file.write_all(body));
        if written.is_err() || fs::rename(&temporary, path).is_err() {
            let _ = fs::remove_file(&temporary);
            return false;
        }
        true
    }

    pub fn refusal_remembered(&self, name: &str) -> bool {
        self.path(name)
            .and_then(|path| fs::metadata(path).ok())
            .is_some_and(|info| info.is_file())
    }

    pub fn remembered_key_refusal(&self, name: &str) -> bool {
        self.path(name)
            .and_then(|path| fs::read(path).ok())
            .is_some_and(|data| data == KEY_REFUSAL_MARKER.as_bytes())
    }

    pub fn remember_refusal(&self, name: &str, key: bool) {
        let (Some(dir), Some(path)) = (self.dir.as_ref(), self.path(name)) else {
            return;
        };
        if create_private_dir(dir).is_err() {
            return;
        }
        let body = if key { KEY_REFUSAL_MARKER } else { "" };
        let _ = private_file(&path, false).and_then(|mut file| file.write_all(body.as_bytes()));
    }

    pub fn forget(&self, name: &str) {
        if let Some(path) = self.path(name) {
            let _ = fs::remove_file(path);
        }
    }
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

fn private_file(path: &Path, create_new: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).truncate(!create_new);
    if create_new {
        options.create_new(true);
    } else {
        options.create(true);
    }
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}
