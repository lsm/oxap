use oxap_provider_catalog::{EnvironmentValue, GLOBAL_BASE_URL_ENV};

use crate::{CompatOptions, Model, ThinkingFormat};

pub const MAX_TOKENS_COMPLETION: &str = "max_completion_tokens";
pub const MAX_TOKENS_PLAIN: &str = "max_tokens";

pub(crate) fn configured_proxy_compat(
    environment: &[EnvironmentValue],
    provider: &str,
) -> Option<CompatOptions> {
    let (provider_flag, options) = match provider {
        "openai" => (
            "OPENAI_BASE_URL_IS_PROXY",
            CompatOptions {
                supports_store: Some(true),
                supports_developer_role: Some(true),
                supports_reasoning_effort: Some(true),
                max_tokens_field: Some(MAX_TOKENS_COMPLETION.into()),
                ..CompatOptions::default()
            },
        ),
        "deepseek" => (
            "DEEPSEEK_BASE_URL_IS_PROXY",
            CompatOptions {
                max_tokens_field: Some(MAX_TOKENS_PLAIN.into()),
                supports_strict_mode: Some(false),
                ..CompatOptions::default()
            },
        ),
        _ => return None,
    };
    let value = |name| {
        environment
            .iter()
            .find(|entry| entry.name == name)
            .map_or("", |entry| entry.value.as_str())
    };
    let flag = if value(GLOBAL_BASE_URL_ENV).is_empty() {
        provider_flag
    } else {
        "OXAP_BASE_URL_IS_PROXY"
    };
    let flag = value(flag);
    (flag == "1" || flag.eq_ignore_ascii_case("true")).then_some(options)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderType {
    Unknown,
    Anthropic,
    OpenAiNative,
    OpenAiCompatible,
    Google,
    Bedrock,
    Azure,
    Ollama,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergedCompat {
    pub supports_store: bool,
    pub supports_developer_role: bool,
    pub supports_reasoning_effort: bool,
    pub supports_usage_in_streaming: bool,
    pub max_tokens_field: String,
    pub requires_tool_result_name: bool,
    pub requires_assistant_after_tool_result: bool,
    pub requires_thinking_as_text: bool,
    pub requires_mistral_tool_ids: bool,
    pub thinking_format: ThinkingFormat,
    pub supports_strict_mode: bool,
}

struct Authority {
    host: String,
    port: String,
}

fn authority(base_url: Option<&str>) -> Option<Authority> {
    let url = base_url?;
    let rest = match url.strip_prefix("//") {
        Some(rest) => rest,
        None => {
            let (scheme, rest) = url.split_once("://")?;
            let mut chars = scheme.chars();
            if !chars.next()?.is_ascii_alphabetic()
                || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            {
                return None;
            }
            rest
        }
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let hostport = rest[..end]
        .rsplit_once('@')
        .map_or(&rest[..end], |(_, h)| h);
    let (host, port) = if let Some(bracketed) = hostport.strip_prefix('[') {
        let (host, after) = bracketed.split_once(']')?;
        match after {
            "" => (host, ""),
            _ => (host, after.strip_prefix(':')?),
        }
    } else {
        hostport.rsplit_once(':').unwrap_or((hostport, ""))
    };
    if !port.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(Authority {
        host: host.to_ascii_lowercase(),
        port: port.into(),
    })
}

fn host_of(base_url: Option<&str>) -> String {
    authority(base_url).map(|a| a.host).unwrap_or_default()
}

fn host_is_or_subdomain_of(host: &str, domain: &str) -> bool {
    host == domain
        || host
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

fn on_domain(base_url: Option<&str>, domains: &[&str]) -> bool {
    let host = host_of(base_url);
    domains.iter().any(|d| host_is_or_subdomain_of(&host, d))
}

pub fn is_anthropic_host(base_url: Option<&str>) -> bool {
    host_of(base_url) == "api.anthropic.com"
}

fn is_bedrock(base_url: Option<&str>) -> bool {
    let host = host_of(base_url);
    let Some((label, _)) = host.split_once('.') else {
        return false;
    };
    [
        "bedrock",
        "bedrock-runtime",
        "bedrock-fips",
        "bedrock-runtime-fips",
    ]
    .contains(&label)
        && ["amazonaws.com", "amazonaws.com.cn"]
            .iter()
            .any(|parent| host_is_or_subdomain_of(&host, parent))
}

fn is_ollama(base_url: Option<&str>) -> bool {
    authority(base_url).is_some_and(|a| {
        a.port == "11434" && ["localhost", "127.0.0.1", "::1"].contains(&a.host.as_str())
    })
}

fn is_google(base_url: Option<&str>) -> bool {
    let host = host_of(base_url);
    if host == "generativelanguage.googleapis.com" || host == "aiplatform.googleapis.com" {
        return true;
    }
    host.strip_suffix("-aiplatform.googleapis.com")
        .is_some_and(|region| !region.is_empty() && !region.contains('.'))
}

fn is_zai(base_url: Option<&str>) -> bool {
    on_domain(base_url, &["zukijourney.com"])
}

fn is_mistral(base_url: Option<&str>) -> bool {
    on_domain(base_url, &["mistral.ai"])
}

pub fn is_openai_host(base_url: Option<&str>) -> bool {
    on_domain(base_url, &["openai.com"])
}

pub fn is_deepseek_model(model: &Model) -> bool {
    model.provider == "deepseek" || on_domain(model.base_url.as_deref(), &["deepseek.com"])
}

pub fn is_command_code_model(model: &Model) -> bool {
    model.provider == "command-code"
}

pub fn is_transparent_openai_proxy(model: &Model) -> bool {
    model.provider == "openai"
        && model.compat.as_ref().is_some_and(|c| {
            c.supports_store == Some(true)
                && c.supports_developer_role == Some(true)
                && c.supports_reasoning_effort == Some(true)
        })
}

pub fn detect_provider_type(base_url: Option<&str>) -> ProviderType {
    let Some(url) = base_url else {
        return ProviderType::Unknown;
    };
    let compatible = [
        "githubcopilot.com",
        "mistral.ai",
        "groq.com",
        "cerebras.ai",
        "zukijourney.com",
        "openrouter.ai",
    ];
    if on_domain(base_url, &["anthropic.com"]) {
        ProviderType::Anthropic
    } else if is_openai_host(base_url) {
        ProviderType::OpenAiNative
    } else if on_domain(base_url, &compatible) {
        ProviderType::OpenAiCompatible
    } else if is_google(base_url) {
        ProviderType::Google
    } else if is_bedrock(base_url) {
        ProviderType::Bedrock
    } else if on_domain(
        base_url,
        &["openai.azure.com", "cognitiveservices.azure.com"],
    ) {
        ProviderType::Azure
    } else if is_ollama(base_url) {
        ProviderType::Ollama
    } else if url.is_empty() {
        ProviderType::Unknown
    } else {
        ProviderType::OpenAiCompatible
    }
}

pub fn merge_compat(model: &Model) -> MergedCompat {
    let base_url = model.base_url.as_deref();
    let kind = detect_provider_type(base_url);
    let is_openai_native = is_openai_host(base_url);
    let honors_native_caps = is_openai_native || is_transparent_openai_proxy(model);
    let compatible = kind == ProviderType::OpenAiCompatible;

    let detected_reasoning =
        is_openai_native || (compatible && on_domain(base_url, &["deepseek.com"]));
    let mut reasoning_effort = honors_native_caps && detected_reasoning;
    if is_deepseek_model(model) {
        reasoning_effort = detected_reasoning || model.reasoning;
    }
    if is_command_code_model(model) {
        reasoning_effort = model.reasoning;
    }
    let thinking_format = if is_zai(base_url) {
        ThinkingFormat::Zai
    } else if compatible
        && on_domain(
            base_url,
            &["dashscope.aliyuncs.com", "dashscope-intl.aliyuncs.com"],
        )
    {
        ThinkingFormat::Qwen
    } else {
        ThinkingFormat::OpenAi
    };
    let max_tokens_field = if is_openai_native {
        MAX_TOKENS_COMPLETION
    } else {
        MAX_TOKENS_PLAIN
    };

    let compat = model.compat.clone().unwrap_or_default();
    MergedCompat {
        supports_store: compat.supports_store.unwrap_or(is_openai_native),
        supports_developer_role: compat.supports_developer_role.unwrap_or(is_openai_native),
        supports_reasoning_effort: compat.supports_reasoning_effort.unwrap_or(reasoning_effort),
        supports_usage_in_streaming: compat.supports_usage_in_streaming.unwrap_or(true),
        max_tokens_field: compat
            .max_tokens_field
            .filter(|field| !field.is_empty())
            .unwrap_or_else(|| max_tokens_field.into()),
        requires_tool_result_name: compat.requires_tool_result_name.unwrap_or(false),
        requires_assistant_after_tool_result: compat
            .requires_assistant_after_tool_result
            .unwrap_or(false),
        requires_thinking_as_text: compat.requires_thinking_as_text.unwrap_or(false),
        requires_mistral_tool_ids: compat
            .requires_mistral_tool_ids
            .unwrap_or(compatible && is_mistral(base_url)),
        thinking_format: compat.thinking_format.unwrap_or(thinking_format),
        supports_strict_mode: compat.supports_strict_mode.unwrap_or(honors_native_caps),
    }
}
