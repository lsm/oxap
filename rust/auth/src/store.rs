use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub const KEYCHAIN_SERVICE: &str = "ai.hyperneo.oap";
pub const KEYCHAIN_ACCOUNT: &str = "auth.shared.json";
pub const LEGACY_KEYCHAIN_ACCOUNT: &str = "auth.json";

const AUTH_FILE: &str = "auth.json";
const STATE_DIR: &str = ".oxap";
const SERVICE_ENV: &str = "OXAP_KEYCHAIN_SERVICE";

#[derive(Clone, PartialEq, Eq)]
pub enum ProviderAuth {
    ApiKey {
        key: String,
        region: Option<String>,
    },
    OAuth {
        refresh: String,
        access: String,
        expires: i64,
        provider_data: Option<String>,
    },
}

impl fmt::Debug for ProviderAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ApiKey { region, .. } => f
                .debug_struct("ApiKey")
                .field("region", region)
                .finish_non_exhaustive(),
            Self::OAuth { expires, .. } => f
                .debug_struct("OAuth")
                .field("expires", expires)
                .finish_non_exhaustive(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("the credential store is not a JSON object")]
    NotAnObject,
    #[error("the credential store is not valid JSON at line {line}, column {column}")]
    Syntax { line: usize, column: usize },
    #[error("the credential entry for {0:?} is malformed")]
    Entry(String),
    #[error("reading {path} failed: {source}")]
    Read { path: PathBuf, source: io::Error },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthStore {
    pub providers: BTreeMap<String, ProviderAuth>,
}

impl AuthStore {
    pub fn parse(content: &str) -> Result<Self, StoreError> {
        let root: Value = serde_json::from_str(content).map_err(|err| StoreError::Syntax {
            line: err.line(),
            column: err.column(),
        })?;
        let Value::Object(root) = root else {
            return Err(StoreError::NotAnObject);
        };
        let mut providers = BTreeMap::new();
        for (id, entry) in root {
            let malformed = || StoreError::Entry(id.clone());
            let entry = entry.as_object().ok_or_else(malformed)?;
            if let Some(auth) = parse_entry(entry).ok_or_else(malformed)? {
                providers.insert(id, auth);
            }
        }
        Ok(Self { providers })
    }

    pub fn to_json(&self) -> String {
        let mut root = Map::new();
        for (id, auth) in &self.providers {
            let mut entry = Map::new();
            match auth {
                ProviderAuth::ApiKey { key, region } => {
                    entry.insert("api_key".into(), key.as_str().into());
                    if let Some(region) = region {
                        entry.insert("region".into(), region.as_str().into());
                    }
                }
                ProviderAuth::OAuth {
                    refresh,
                    access,
                    expires,
                    provider_data,
                } => {
                    entry.insert("refresh".into(), refresh.as_str().into());
                    entry.insert("access".into(), access.as_str().into());
                    entry.insert("expires".into(), (*expires).into());
                    if let Some(data) = provider_data {
                        entry.insert("provider_data".into(), data.as_str().into());
                    }
                }
            }
            root.insert(id.clone(), Value::Object(entry));
        }
        Value::Object(root).to_string()
    }

    pub fn load_file(home: &Path) -> Result<Self, StoreError> {
        let path = auth_file(home);
        match std::fs::read_to_string(&path) {
            Ok(content) => Self::parse(&content),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(StoreError::Read { path, source }),
        }
    }
}

impl AuthStore {
    pub fn save_file(&self, home: &Path) -> io::Result<()> {
        let dir = state_dir(home);
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&dir)?;
        let created = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let nonce =
            crate::oauth::random_state().map_err(|error| io::Error::other(error.to_string()))?;
        let staged = dir.join(format!("{AUTH_FILE}.tmp.{created}.{nonce}"));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let saved = options
            .open(&staged)
            .and_then(|mut file| {
                file.write_all(self.to_json().as_bytes())?;
                file.sync_all()
            })
            .and_then(|()| std::fs::rename(&staged, auth_file(home)));
        if saved.is_err() {
            let _ = std::fs::remove_file(&staged);
        }
        saved
    }
}

fn parse_entry(entry: &Map<String, Value>) -> Option<Option<ProviderAuth>> {
    let text = |name: &str| entry.get(name).map(Value::as_str);
    let optional = |name: &str| match text(name) {
        None => Some(None),
        Some(value) => value.map(|value| Some(value.to_owned())),
    };
    if let Some(key) = text("api_key") {
        return Some(Some(ProviderAuth::ApiKey {
            key: key?.to_owned(),
            region: optional("region")?,
        }));
    }
    let Some(refresh) = text("refresh") else {
        return Some(None);
    };
    Some(Some(ProviderAuth::OAuth {
        refresh: refresh?.to_owned(),
        access: text("access")??.to_owned(),
        expires: entry.get("expires")?.as_i64()?,
        provider_data: optional("provider_data")?,
    }))
}

pub fn state_dir(home: &Path) -> PathBuf {
    home.join(STATE_DIR)
}

pub fn auth_file(home: &Path) -> PathBuf {
    state_dir(home).join(AUTH_FILE)
}

pub fn keychain_service() -> String {
    keychain_service_in(|name| std::env::var(name).ok())
}

pub fn keychain_service_in(env: impl Fn(&str) -> Option<String>) -> String {
    env(SERVICE_ENV)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| KEYCHAIN_SERVICE.to_owned())
}
