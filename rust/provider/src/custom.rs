use std::collections::BTreeMap;
use std::path::Path;

use oxap_provider_catalog::{
    normalize_versioned_base_url, Catalog, Endpoint, EnvironmentValue, HeaderValue, Provider,
};
use serde_json::{Map, Value};

use crate::{CompatOptions, DiscoveredModel, ListedModel, Model, ThinkingFormat};

pub const MAX_CONFIG_BYTES: u64 = 2 * 1024 * 1024;
const SUPPORTED_APIS: [&str; 3] = [
    "openai-completions",
    "openai-responses",
    "anthropic-messages",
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

pub fn load(catalog: &Catalog, environment: &[EnvironmentValue]) -> Vec<CustomProvider> {
    let home = environment.iter().find(|held| held.name == "HOME");
    let Some(home) = home.filter(|home| !home.value.is_empty()) else {
        return Vec::new();
    };
    let path = Path::new(&home.value).join(".oxap/providers.json");
    let fits = std::fs::metadata(&path).is_ok_and(|held| held.len() <= MAX_CONFIG_BYTES);
    let text = fits.then(|| std::fs::read_to_string(&path).ok()).flatten();
    text.and_then(|text| parse(&text, catalog, environment).ok())
        .unwrap_or_default()
}

pub fn parse(
    text: &str,
    catalog: &Catalog,
    environment: &[EnvironmentValue],
) -> Result<Vec<CustomProvider>, ConfigError> {
    let root: Value = serde_json::from_str(text).map_err(|_| ConfigError::InvalidConfig)?;
    let root = root.as_object().ok_or(ConfigError::InvalidConfig)?;
    if root.get("overrides").is_some_and(|list| !list.is_array()) {
        return Err(ConfigError::InvalidConfig);
    }
    let Some(list) = root.get("providers") else {
        return Ok(Vec::new());
    };
    let mut providers: Vec<CustomProvider> = Vec::new();
    for item in list.as_array().ok_or(ConfigError::InvalidConfig)? {
        let item = item.as_object().ok_or(ConfigError::InvalidConfig)?;
        let provider = provider(item, catalog, environment)?;
        if providers.iter().any(|held| held.row.id == provider.row.id) {
            return Err(ConfigError::DuplicateProviderId);
        }
        providers.push(provider);
    }
    Ok(providers)
}

fn provider(
    item: &Map<String, Value>,
    catalog: &Catalog,
    environment: &[EnvironmentValue],
) -> Result<CustomProvider, ConfigError> {
    let text = |key: &str| item.get(key).and_then(Value::as_str);
    let limits = |held: &Map<String, Value>| {
        let figure = |key: &str| {
            held.get(key)
                .and_then(Value::as_u64)
                .and_then(|value| u32::try_from(value).ok())
        };
        Limits {
            context_window: figure("context_window"),
            max_tokens: figure("max_tokens"),
        }
    };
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
