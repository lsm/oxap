use std::collections::BTreeMap;

use crate::{
    baseurl::first_env_value, normalize_kimi_region, Catalog, EnvironmentValue, HeaderValue,
};

pub const CATALOG_LOADER_ROWS: [&str; 20] = [
    "deepseek",
    "openrouter",
    "opencode-zen",
    "opencode-go",
    "vercel",
    "zenmux",
    "command-code",
    "deepinfra",
    "zai-coding-plan",
    "alibaba-coding-plan",
    "minimax-coding-plan",
    "tencent-coding-plan",
    "volcengine-coding-plan",
    "openai",
    "anthropic",
    "kimi",
    "xiaomi-token-plan-cn",
    "xiaomi-token-plan-sgp",
    "xiaomi-token-plan-ams",
    "xiaomi",
];

pub const LOADER_WIRES: [&str; 4] = [
    "anthropic-messages",
    "openai-completions",
    "openai-responses",
    "ollama",
];

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("a required provider header environment variable is missing or empty")]
pub struct MissingHeader;

fn request_suffix(provider: &str, wire: &str) -> Option<&'static str> {
    match (provider, wire) {
        ("github-copilot", "openai-completions") => Some("/chat/completions"),
        (_, "openai-completions") => Some("/v1/chat/completions"),
        (_, "openai-responses") => Some("/v1/responses"),
        (_, "openai-codex-responses") => Some("/responses"),
        (_, "anthropic-messages") => Some("/v1/messages"),
        (_, "ollama") => Some("/api/chat"),
        _ => None,
    }
}

fn join(base: &str, suffix: &str, carries_version: bool) -> String {
    let trimmed = base.trim_end_matches('/');
    if trimmed.ends_with(suffix) {
        return trimmed.to_owned();
    }
    let suffix = match suffix.strip_prefix("/v1") {
        Some(rest) if carries_version && rest.starts_with('/') => rest,
        _ => suffix,
    };
    format!("{trimmed}{suffix}")
}

pub fn served_by_catalog_loader(id: &str) -> bool {
    CATALOG_LOADER_ROWS.contains(&id)
}

pub fn overridden_wire(id: &str) -> &'static str {
    if id == "deepseek" {
        "openai-completions"
    } else {
        ""
    }
}

pub fn request_url_for_base(base_url: &str, wire: &str) -> Option<String> {
    Some(join(base_url, request_suffix("", wire)?, false))
}

pub fn models_url_for_base(
    base_url: &str,
    path: &str,
    carries_version: bool,
    overridden: bool,
) -> String {
    if carries_version && overridden {
        join(base_url, &format!("/v1{path}"), false)
    } else {
        join(base_url, path, carries_version)
    }
}

impl Catalog {
    pub fn matches_oauth_base_url(&self, id: &str, base_url: &str) -> bool {
        self.oauth_origin(id)
            .is_some_and(|origin| origin.exact.iter().any(|allowed| allowed == base_url))
            || self.forwards_login_to(id, base_url)
    }

    pub fn forwards_login_to(&self, id: &str, base_url: &str) -> bool {
        let wanted = base_url.trim_end_matches('/');
        self.provider(id).is_some_and(|row| {
            row.forwards_stored
                && row.endpoints.iter().any(|endpoint| {
                    endpoint.catalogued_carries_version.is_some()
                        && endpoint.base_url.trim_end_matches('/') == wanted
                })
        })
    }

    pub fn carries_version(&self, id: &str, base_url: &str) -> bool {
        let wanted = base_url.trim_end_matches('/');
        self.endpoints(id)
            .iter()
            .find(|endpoint| endpoint.base_url.trim_end_matches('/') == wanted)
            .is_some_and(|endpoint| endpoint.carries_version)
    }

    pub fn models_url(&self, id: &str, region: &str) -> Option<String> {
        let path = self.models_endpoint(id);
        if path.is_empty() {
            return None;
        }
        let endpoint = self
            .endpoints(id)
            .iter()
            .find(|endpoint| endpoint.region == region)?;
        Some(match endpoint.catalogued_carries_version {
            Some(catalogued) if !endpoint.carries_version => {
                models_url_for_base(&endpoint.base_url, path, catalogued, true)
            }
            _ => join(&endpoint.base_url, path, endpoint.carries_version),
        })
    }

    pub fn request_url(&self, id: &str, wire: &str, region: &str) -> Option<String> {
        let suffix = request_suffix(id, wire)?;
        let endpoint = self
            .endpoints(id)
            .iter()
            .find(|endpoint| endpoint.wire == wire && endpoint.region == region)?;
        Some(join(&endpoint.base_url, suffix, endpoint.carries_version))
    }

    pub fn request_url_for_wire(&self, id: &str, wire: &str, base_url: &str) -> Option<String> {
        let suffix = request_suffix(id, wire)?;
        Some(join(base_url, suffix, self.carries_version(id, base_url)))
    }

    pub fn model_request_url(&self, id: &str, wire: &str, base_url: &str) -> Option<String> {
        let suffix = request_suffix(id, wire)?;
        let carries =
            self.carries_version(id, base_url) || base_url.trim_end_matches('/').ends_with("/v1");
        Some(join(base_url, suffix, carries))
    }

    pub fn session_header(&self, id: &str, wire: &str) -> Option<&str> {
        self.endpoints(id)
            .iter()
            .filter(|endpoint| endpoint.wire == wire)
            .find_map(|endpoint| {
                Some(endpoint.session_header.as_str()).filter(|header| !header.is_empty())
            })
    }

    pub fn loader_order(&self) -> Vec<&str> {
        let served = |coding_plan: bool| {
            self.providers.iter().filter(move |row| {
                (row.offering == "coding_plan") == coding_plan && served_by_catalog_loader(&row.id)
            })
        };
        served(true)
            .chain(served(false))
            .map(|row| row.id.as_str())
            .collect()
    }

    pub fn region_from_value(&self, id: &str, value: &str) -> String {
        let trimmed = value.trim_matches([' ', '\t', '\r', '\n']);
        if trimmed.is_empty() {
            return String::new();
        }
        if id == "kimi" {
            let normalized = normalize_kimi_region(trimmed);
            if !normalized.is_empty() {
                return normalized.into();
            }
        }
        self.endpoints(id)
            .iter()
            .find(|endpoint| {
                !endpoint.region.is_empty() && endpoint.region.eq_ignore_ascii_case(trimmed)
            })
            .map(|endpoint| endpoint.region.clone())
            .unwrap_or_default()
    }

    pub fn resolve_region(&self, env: &[EnvironmentValue], id: &str) -> String {
        let region = self.region_from_value(id, &first_env_value(env, self.region_env(id)));
        if region.is_empty() {
            self.default_region(id).into()
        } else {
            region
        }
    }

    pub fn resolve_headers(
        &self,
        env: &[EnvironmentValue],
        id: &str,
    ) -> Result<BTreeMap<String, String>, MissingHeader> {
        let Some(row) = self.provider(id) else {
            return Ok(BTreeMap::new());
        };
        let mut headers = BTreeMap::new();
        for (name, source) in &row.headers {
            let value = match source {
                HeaderValue::Literal(literal) => literal.clone(),
                HeaderValue::Environment { env: wanted } => {
                    let value = first_env_value(env, wanted);
                    if value.is_empty() {
                        return Err(MissingHeader);
                    }
                    value
                }
            };
            headers.insert(name.clone(), value);
        }
        Ok(headers)
    }
}
