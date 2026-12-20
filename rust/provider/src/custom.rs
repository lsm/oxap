use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use oxap_provider_catalog::{
    global_base_url, normalize_versioned_base_url, overridden_wire, Catalog, Endpoint,
    EnvironmentValue, HeaderValue, Provider, CATALOG_LOADER_ROWS,
};
use serde_json::{Map, Value};

use crate::{CompatOptions, DiscoveredModel, ListedModel, Model, ThinkingFormat};

pub const MAX_CONFIG_BYTES: u64 = 2 * 1024 * 1024;
const SUPPORTED_APIS: [&str; 3] = [
    "openai-completions",
    "openai-responses",
    "anthropic-messages",
];
const OVERRIDE_MEMBERS: [&str; 6] = [
    "base_url",
    "carries_version",
    "forwards_credential",
    "headers",
    "id",
    "models",
];
const CONTEXT_WINDOW: u32 = 128_000;
const MAX_TOKENS: u32 = 32_768;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    InvalidConfig,
    MissingProviderId,
    InvalidProviderId,
    ReservedProviderId,
    DuplicateProviderId,
    MissingBaseUrl,
    InvalidBaseUrl,
    UnsupportedApi,
    InvalidAuthMode,
    InvalidHeaderEnvironment,
    MissingHeaderEnvironment,
    UnknownProviderId,
    DuplicateOverride,
    ForbiddenOverrideMember,
    WrongTypedOverrideMember,
    UnsupportedOverrideRow,
}

#[derive(Default)]
pub struct Config {
    pub providers: Vec<CustomProvider>,
    pub overrides: Vec<Override>,
}

pub struct Override {
    pub id: String,
    base_url: Option<String>,
    carries_version: bool,
    forwards_credential: bool,
    headers: BTreeMap<String, HeaderValue>,
    specs: Vec<(String, String, Limits)>,
}

pub struct CustomProvider {
    pub row: Provider,
    template: Model,
    limits: Limits,
    specs: Vec<(String, String, Limits)>,
}

#[derive(Clone, Copy, Default)]
struct Limits {
    context_window: Option<u32>,
    max_tokens: Option<u32>,
}

impl CustomProvider {
    pub fn models(&self, found: Option<&[DiscoveredModel]>) -> Vec<ListedModel> {
        let spec = |id: &str| self.specs.iter().find(|spec| spec.0 == id);
        let Some(found) = found else {
            let specs = self.specs.iter();
            return specs
                .map(|(id, name, limits)| self.listed(id, name, *limits, None))
                .collect();
        };
        let allowed = found
            .iter()
            .filter(|found| self.specs.is_empty() || spec(&found.id).is_some());
        allowed
            .map(|found| match spec(&found.id) {
                Some((_, name, limits)) => self.listed(&found.id, name, *limits, Some(found)),
                None => self.listed(&found.id, &found.id, Limits::default(), Some(found)),
            })
            .collect()
    }

    fn listed(
        &self,
        id: &str,
        name: &str,
        declared: Limits,
        found: Option<&DiscoveredModel>,
    ) -> ListedModel {
        let reported = |value: u32| (value != 0).then_some(value);
        let context_window = declared
            .context_window
            .or_else(|| found.and_then(|found| reported(found.context_window)))
            .or(self.limits.context_window)
            .unwrap_or(CONTEXT_WINDOW);
        let max_tokens = declared
            .max_tokens
            .or_else(|| found.and_then(|found| reported(found.max_tokens)))
            .or(self.limits.max_tokens)
            .unwrap_or(MAX_TOKENS);
        ListedModel {
            model: Model {
                id: id.to_owned(),
                name: name.to_owned(),
                context_window,
                max_tokens,
                ..self.template.clone()
            },
            name: name.to_owned(),
            context_window,
            image_input: found.is_some_and(|found| found.image_input == Some(true)),
            discovered: found.is_some(),
            published: Map::new(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum NewAuth<'a> {
    Stored,
    Env(&'a str),
    None,
}

#[derive(Clone, Copy, Debug)]
pub struct NewProvider<'a> {
    pub id: &'a str,
    pub base_url: &'a str,
    pub api: Option<&'a str>,
    pub auth: NewAuth<'a>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    Config(ConfigError),
    NotDeclared,
    NoHome,
    Io(ErrorKind),
}

impl From<ConfigError> for EditError {
    fn from(error: ConfigError) -> Self {
        EditError::Config(error)
    }
}

impl From<std::io::Error> for EditError {
    fn from(error: std::io::Error) -> Self {
        EditError::Io(error.kind())
    }
}

fn config_path(environment: &[EnvironmentValue]) -> Option<PathBuf> {
    let home = environment.iter().find(|held| held.name == "HOME")?;
    (!home.value.is_empty()).then(|| Path::new(&home.value).join(".oxap/providers.json"))
}

pub fn append_provider(
    existing: Option<&str>,
    new: &NewProvider,
    catalog: &Catalog,
    environment: &[EnvironmentValue],
) -> Result<String, ConfigError> {
    let mut root = match existing {
        Some(text) => {
            parse(text, catalog, environment)?;
            serde_json::from_str(text).map_err(|_| ConfigError::InvalidConfig)?
        }
        None => Value::Object(Map::new()),
    };
    let mut entry = Map::new();
    entry.insert("id".into(), new.id.into());
    entry.insert("base_url".into(), new.base_url.into());
    if let Some(api) = new.api {
        entry.insert("api".into(), api.into());
    }
    match new.auth {
        NewAuth::Stored => {}
        NewAuth::Env(name) => {
            entry.insert("auth".into(), serde_json::json!({"env": name}));
        }
        NewAuth::None => {
            entry.insert("auth".into(), "none".into());
        }
    }
    let root_map = root.as_object_mut().ok_or(ConfigError::InvalidConfig)?;
    let providers = root_map
        .entry("providers")
        .or_insert(Value::Array(Vec::new()));
    let providers = providers.as_array_mut().ok_or(ConfigError::InvalidConfig)?;
    providers.push(Value::Object(entry));
    checked(&root, catalog, environment)
}

pub fn drop_provider(
    existing: &str,
    id: &str,
    catalog: &Catalog,
    environment: &[EnvironmentValue],
) -> Result<String, EditError> {
    parse(existing, catalog, environment)?;
    let mut root: Value = serde_json::from_str(existing).map_err(|_| ConfigError::InvalidConfig)?;
    let providers = root.get_mut("providers").ok_or(EditError::NotDeclared)?;
    let providers = providers.as_array_mut().ok_or(ConfigError::InvalidConfig)?;
    let declared = providers.len();
    providers.retain(|item| item.get("id").and_then(Value::as_str) != Some(id));
    if providers.len() == declared {
        return Err(EditError::NotDeclared);
    }
    Ok(checked(&root, catalog, environment)?)
}

fn checked(
    root: &Value,
    catalog: &Catalog,
    environment: &[EnvironmentValue],
) -> Result<String, ConfigError> {
    let text = serde_json::to_string_pretty(root).map_err(|_| ConfigError::InvalidConfig)?;
    parse(&text, catalog, environment)?;
    Ok(text)
}

pub fn add_provider(
    new: &NewProvider,
    catalog: &Catalog,
    environment: &[EnvironmentValue],
) -> Result<PathBuf, EditError> {
    let path = config_path(environment).ok_or(EditError::NoHome)?;
    let existing = match read(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        read => Some(read?),
    };
    let text = append_provider(existing.as_deref(), new, catalog, environment)?;
    std::fs::create_dir_all(path.with_file_name(""))?;
    replace(&path, &text)?;
    Ok(path)
}

pub fn delete_provider(
    id: &str,
    catalog: &Catalog,
    environment: &[EnvironmentValue],
) -> Result<PathBuf, EditError> {
    let path = config_path(environment).ok_or(EditError::NoHome)?;
    let existing = match read(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Err(EditError::NotDeclared),
        read => read?,
    };
    let text = drop_provider(&existing, id, catalog, environment)?;
    replace(&path, &text)?;
    Ok(path)
}

fn read(path: &Path) -> std::io::Result<String> {
    if std::fs::metadata(path)?.len() > MAX_CONFIG_BYTES {
        return Err(ErrorKind::InvalidData.into());
    }
    std::fs::read_to_string(path)
}

fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let staged = path.with_extension("json.tmp");
    match std::fs::remove_file(&staged) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.write(true).create_new(true).open(&staged);
    let written = written.and_then(|mut file| file.write_all(text.as_bytes()));
    let replaced = written.and_then(|()| std::fs::rename(&staged, path));
    if replaced.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    replaced
}

pub fn load(catalog: &Catalog, environment: &[EnvironmentValue]) -> Config {
    load_strict(catalog, environment).unwrap_or_default()
}

pub fn load_strict(catalog: &Catalog, environment: &[EnvironmentValue]) -> Option<Config> {
    let Some(path) = config_path(environment) else {
        return Some(Config::default());
    };
    match read(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Some(Config::default()),
        text => parse(&text.ok()?, catalog, environment).ok(),
    }
}

pub fn parse(
    text: &str,
    catalog: &Catalog,
    environment: &[EnvironmentValue],
) -> Result<Config, ConfigError> {
    let root: Value = serde_json::from_str(text).map_err(|_| ConfigError::InvalidConfig)?;
    let root = root.as_object().ok_or(ConfigError::InvalidConfig)?;
    let empty = Vec::new();
    let list = match root.get("providers") {
        None => &empty,
        Some(list) => list.as_array().ok_or(ConfigError::InvalidConfig)?,
    };
    let mut providers: Vec<CustomProvider> = Vec::new();
    for item in list {
        let item = item.as_object().ok_or(ConfigError::InvalidConfig)?;
        let provider = provider(item, catalog, environment)?;
        if providers.iter().any(|held| held.row.id == provider.row.id) {
            return Err(ConfigError::DuplicateProviderId);
        }
        providers.push(provider);
    }
    let mut config = Config {
        providers,
        overrides: Vec::new(),
    };
    let Some(list) = root.get("overrides") else {
        return Ok(config);
    };
    for item in list.as_array().ok_or(ConfigError::InvalidConfig)? {
        let item = item.as_object().ok_or(ConfigError::InvalidConfig)?;
        let held = overriding(item, catalog, environment)?;
        if config.overrides.iter().any(|seen| seen.id == held.id) {
            return Err(ConfigError::DuplicateOverride);
        }
        config.overrides.push(held);
    }
    Ok(config)
}

fn provider(
    item: &Map<String, Value>,
    catalog: &Catalog,
    environment: &[EnvironmentValue],
) -> Result<CustomProvider, ConfigError> {
    let text = |key: &str| item.get(key).and_then(Value::as_str);
    let id = text("id").filter(|id| !id.is_empty());
    let id = id.ok_or(ConfigError::MissingProviderId)?;
    let named = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    if !id.chars().all(named) {
        return Err(ConfigError::InvalidProviderId);
    }
    let grouped = catalog
        .providers
        .iter()
        .any(|row| row.credential_group == id);
    if catalog.provider(id).is_some() || grouped {
        return Err(ConfigError::ReservedProviderId);
    }
    let raw = text("base_url").ok_or(ConfigError::MissingBaseUrl)?;
    let stated = item.get("carries_version").and_then(Value::as_bool);
    let base_url = base_url(raw, stated)?;
    let api = text("api").unwrap_or("openai-completions");
    if !SUPPORTED_APIS.contains(&api) {
        return Err(ConfigError::UnsupportedApi);
    }
    let (auth, credential_env) = match item.get("auth") {
        None => ("api_key", Vec::new()),
        Some(Value::String(mode)) if mode == "none" => ("none", Vec::new()),
        Some(Value::Object(held)) => match held.get("env").and_then(Value::as_str) {
            Some(name) if !name.is_empty() => ("api_key", vec![name.to_owned()]),
            _ => return Err(ConfigError::InvalidAuthMode),
        },
        Some(_) => return Err(ConfigError::InvalidAuthMode),
    };
    let headers = headers(item, environment)?;
    let specs = specs(item)?;
    let compat = item
        .get("capabilities")
        .and_then(Value::as_object)
        .and_then(capabilities);
    Ok(CustomProvider {
        template: Model {
            api: api.to_owned(),
            provider: id.to_owned(),
            base_url: Some(base_url.to_owned()),
            compat,
            allows_anonymous: auth == "none",
            reasoning: item.get("reasoning").and_then(Value::as_bool) == Some(true),
            ..Model::default()
        },
        limits: limits(item),
        specs,
        row: Provider {
            id: id.to_owned(),
            display_name: text("name").unwrap_or(id).to_owned(),
            auth: vec![auth.to_owned()],
            credential_env,
            wires: vec![api.to_owned()],
            endpoints: vec![Endpoint {
                wire: api.to_owned(),
                base_url: base_url.to_owned(),
                carries_version: stated == Some(true),
                ..Endpoint::default()
            }],
            headers,
            ..Provider::default()
        },
    })
}

fn overriding(
    item: &Map<String, Value>,
    catalog: &Catalog,
    environment: &[EnvironmentValue],
) -> Result<Override, ConfigError> {
    if item
        .keys()
        .any(|key| !OVERRIDE_MEMBERS.contains(&key.as_str()))
    {
        return Err(ConfigError::ForbiddenOverrideMember);
    }
    let typed = |key: &str, kind: fn(&Value) -> bool| match item.get(key) {
        Some(value) if !kind(value) => Err(ConfigError::WrongTypedOverrideMember),
        held => Ok(held),
    };
    let id = typed("id", Value::is_string)?.and_then(Value::as_str);
    let id = id.ok_or(ConfigError::MissingProviderId)?;
    if catalog.provider(id).is_none() {
        return Err(ConfigError::UnknownProviderId);
    }
    if id == "github-copilot" {
        return Err(ConfigError::UnsupportedOverrideRow);
    }
    let stated = typed("carries_version", Value::is_boolean)?.and_then(Value::as_bool);
    let forwards = typed("forwards_credential", Value::is_boolean)?.and_then(Value::as_bool);
    let raw = typed("base_url", Value::is_string)?.and_then(Value::as_str);
    let base_url = raw.map(|raw| base_url(raw, stated)).transpose()?;
    typed("headers", Value::is_object)?;
    typed("models", Value::is_array)?;
    Ok(Override {
        id: id.to_owned(),
        base_url: base_url.map(str::to_owned),
        carries_version: stated == Some(true),
        forwards_credential: forwards == Some(true),
        headers: headers(item, environment)?,
        specs: specs(item)?,
    })
}

impl Override {
    pub fn apply(&self, catalog: &mut Catalog, environment: &[EnvironmentValue]) -> bool {
        let accepts = CATALOG_LOADER_ROWS.contains(&self.id.as_str())
            || matches!(self.id.as_str(), "anthropic" | "openai-codex");
        let given = global_base_url(environment);
        let named = catalog.first_base_url_env(&self.id).to_owned();
        let row_given = environment
            .iter()
            .find(|held| !named.is_empty() && held.name == named && !held.value.is_empty());
        let given = match given.is_empty() {
            true => row_given.map_or("", |held| held.value.as_str()),
            false => given.as_str(),
        };
        let given = given.trim_end_matches('/');
        let row = catalog.providers.iter_mut().find(|row| row.id == self.id);
        let Some(row) = row.filter(|_| accepts) else {
            return false;
        };
        if let Some(base_url) = &self.base_url {
            if !given.is_empty() && normalize_versioned_base_url(given) != base_url.as_str() {
                return false;
            }
            let origin = |url: &str| reqwest::Url::parse(url).ok().map(|url| url.origin());
            let known = row
                .endpoints
                .iter()
                .any(|endpoint| origin(&endpoint.base_url) == origin(base_url));
            let wire = match overridden_wire(&self.id) {
                "" => row.first_implemented_wire().to_owned(),
                moved => moved.to_owned(),
            };
            let moved = row.endpoints.iter_mut().filter(|endpoint| {
                endpoint.wire == wire && endpoint.base_url.trim_end_matches('/') != base_url
            });
            let mut redirected = false;
            for endpoint in moved {
                redirected = true;
                endpoint.catalogued_carries_version = Some(endpoint.carries_version);
                endpoint.base_url.clone_from(base_url);
                endpoint.carries_version = self.carries_version;
            }
            row.withholds_stored = redirected && !known && !self.forwards_credential;
            row.forwards_stored = redirected && self.forwards_credential;
        }
        if !self.specs.is_empty() {
            row.models = self
                .specs
                .iter()
                .map(|(id, name, limits)| oxap_provider_catalog::Model {
                    id: id.clone(),
                    name: name.clone(),
                    context_window: limits.context_window.map_or(0, i64::from),
                    max_tokens: limits.max_tokens.map_or(0, i64::from),
                    ..oxap_provider_catalog::Model::default()
                })
                .collect();
        }
        for (name, value) in &self.headers {
            row.headers
                .retain(|held, _| !held.eq_ignore_ascii_case(name));
            row.headers.insert(name.clone(), value.clone());
        }
        true
    }

    pub fn model_ids(&self) -> impl Iterator<Item = &str> {
        self.specs.iter().map(|spec| spec.0.as_str())
    }

    pub fn narrow(&self, models: &mut Vec<ListedModel>) {
        if self.specs.is_empty() {
            return;
        }
        let spec = |id: &str| self.specs.iter().find(|spec| spec.0 == id);
        let own = |listed: &ListedModel| listed.model.provider == self.id;
        models.retain(|listed| !own(listed) || spec(&listed.model.id).is_some());
        for listed in models.iter_mut().filter(|listed| own(listed)) {
            let Some((id, name, limits)) = spec(&listed.model.id) else {
                continue;
            };
            if name != id {
                listed.name.clone_from(name);
                listed.model.name.clone_from(name);
            }
            if let Some(window) = limits.context_window {
                listed.context_window = window;
                listed.model.context_window = window;
            }
            if let Some(tokens) = limits.max_tokens {
                listed.model.max_tokens = tokens;
            }
        }
    }
}

fn base_url(raw: &str, stated: Option<bool>) -> Result<&str, ConfigError> {
    let base_url = match stated {
        Some(true) => raw.trim_end_matches('/'),
        _ => normalize_versioned_base_url(raw),
    };
    if base_url.is_empty() {
        return Err(ConfigError::MissingBaseUrl);
    }
    let parsed = reqwest::Url::parse(base_url).map_err(|_| ConfigError::InvalidBaseUrl)?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(ConfigError::InvalidBaseUrl);
    }
    Ok(base_url)
}

fn limits(held: &Map<String, Value>) -> Limits {
    let figure = |key: &str| {
        held.get(key)
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
    };
    Limits {
        context_window: figure("context_window"),
        max_tokens: figure("max_tokens"),
    }
}

fn headers(
    item: &Map<String, Value>,
    environment: &[EnvironmentValue],
) -> Result<BTreeMap<String, HeaderValue>, ConfigError> {
    let mut headers = BTreeMap::new();
    let declared = item.get("headers").and_then(Value::as_object).into_iter();
    for (name, value) in declared.flatten().filter(|(name, _)| !name.is_empty()) {
        let value = match value {
            Value::String(literal) => HeaderValue::Literal(literal.clone()),
            Value::Object(source) if source.len() == 1 => match source.get("env") {
                Some(Value::String(env)) if !env.is_empty() => {
                    let set = environment
                        .iter()
                        .any(|held| &held.name == env && !held.value.is_empty());
                    if !set {
                        return Err(ConfigError::MissingHeaderEnvironment);
                    }
                    HeaderValue::Environment { env: env.clone() }
                }
                _ => return Err(ConfigError::InvalidHeaderEnvironment),
            },
            _ => return Err(ConfigError::InvalidHeaderEnvironment),
        };
        headers.insert(name.clone(), value);
    }
    Ok(headers)
}

fn specs(item: &Map<String, Value>) -> Result<Vec<(String, String, Limits)>, ConfigError> {
    let mut specs = Vec::new();
    let listed = match item.get("models") {
        None => &Vec::new(),
        Some(models) => models.as_array().ok_or(ConfigError::InvalidConfig)?,
    };
    for spec in listed {
        let (id, name, held) = match spec {
            Value::String(id) if id.is_empty() => continue,
            Value::String(id) => (id.as_str(), id.as_str(), Limits::default()),
            Value::Object(held) => {
                let id = held.get("id").and_then(Value::as_str);
                let id = id.filter(|id| !id.is_empty());
                let id = id.ok_or(ConfigError::InvalidConfig)?;
                let name = held.get("name").and_then(Value::as_str).unwrap_or(id);
                (id, name, limits(held))
            }
            _ => return Err(ConfigError::InvalidConfig),
        };
        specs.push((id.to_owned(), name.to_owned(), held));
    }
    Ok(specs)
}

fn capabilities(held: &Map<String, Value>) -> Option<CompatOptions> {
    let flag = |key: &str| held.get(key).and_then(Value::as_bool);
    let named = |key: &str, allowed: &[&str]| {
        let value = held.get(key).and_then(Value::as_str)?;
        allowed.contains(&value).then_some(value)
    };
    let options = CompatOptions {
        supports_anthropic_cache_ttl: flag("cache_ttl"),
        supports_reasoning_effort: flag("reasoning_effort"),
        supports_developer_role: flag("developer_role"),
        supports_store: flag("store"),
        supports_strict_mode: flag("strict_mode"),
        requires_thinking_as_text: flag("thinking_as_text"),
        supports_usage_in_streaming: flag("usage_in_streaming"),
        max_tokens_field: named("max_tokens_field", &["max_tokens", "max_completion_tokens"])
            .map(str::to_owned),
        thinking_format: named("thinking_format", &["zai", "qwen", "openai"]).map(|format| {
            match format {
                "zai" => ThinkingFormat::Zai,
                "qwen" => ThinkingFormat::Qwen,
                _ => ThinkingFormat::OpenAi,
            }
        }),
        ..CompatOptions::default()
    };
    (options != CompatOptions::default()).then_some(options)
}
