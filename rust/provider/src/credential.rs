use std::fmt;

use crate::Model;

pub const OPENAI_ANONYMOUS_BLOCKED: [&str; 4] = ["openai", "deepseek", "kimi", "github-copilot"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissingApiKey;

impl fmt::Display for MissingApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("missing api key")
    }
}

impl std::error::Error for MissingApiKey {}

pub type CredentialEnv<'a> = &'a dyn Fn(&str) -> Option<String>;

pub fn allows_anonymous(model: &Model) -> bool {
    model.allows_anonymous && !OPENAI_ANONYMOUS_BLOCKED.contains(&model.provider.as_str())
}

pub fn resolve_api_key(
    model: &Model,
    caller: &str,
    from_env: Option<CredentialEnv<'_>>,
) -> Result<String, MissingApiKey> {
    if !caller.is_empty() {
        return Ok(caller.to_owned());
    }
    if let Some(key) = from_env
        .and_then(|lookup| lookup(&model.provider))
        .filter(|key| !key.is_empty())
    {
        return Ok(key);
    }
    if allows_anonymous(model) {
        return Ok(String::new());
    }
    Err(MissingApiKey)
}

pub fn bearer_value(key: &str) -> String {
    if key.is_empty() {
        return String::new();
    }
    format!("Bearer {key}")
}
