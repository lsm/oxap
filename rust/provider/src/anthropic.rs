use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use crate::request::deepseek_effort;
use crate::{
    is_anthropic_host, pre_transform, replayable_tool_arguments, ContentPart, Context, ImagePart,
    Message, Model, StopReason, ToolChoice, ToolResult, TransformConfig, UserContent,
};

pub const OAUTH_SYSTEM_TEXT: &str = "You are Claude Code, Anthropic's official CLI for Claude.";
pub const OAUTH_USER_AGENT: &str = "claude-cli/2.1.2 (external, cli)";
pub const BETA_FLAGS_PLAIN: &str =
    "fine-grained-tool-streaming-2025-05-14,interleaved-thinking-2025-05-14";
pub const BETA_FLAGS_OAUTH: &str = "claude-code-20250219,oauth-2025-04-20,fine-grained-tool-streaming-2025-05-14,interleaved-thinking-2025-05-14";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheRetention {
    Short,
    Long,
    None,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnthropicOptions {
    pub max_tokens: Option<u32>,
    pub temperature: Option<f64>,
    pub cache_retention: Option<CacheRetention>,
    pub thinking_enabled: bool,
    pub thinking_budget_tokens: Option<u32>,
    pub thinking_effort: String,
    pub thinking_level: String,
    pub user_id: Option<String>,
    pub tool_choice: Option<ToolChoice>,
}

pub fn is_oauth_token(key: &str) -> bool {
    key.contains("sk-ant-oat")
}

pub fn build_anthropic_headers(
    api_key: &str,
    model_headers: &[(String, String)],
) -> Vec<(String, String)> {
    let pairs: Vec<(&str, String)> = if api_key.is_empty() {
        vec![("anthropic-beta", BETA_FLAGS_PLAIN.into())]
    } else if is_oauth_token(api_key) {
        vec![
            ("authorization", format!("Bearer {api_key}")),
            ("anthropic-beta", BETA_FLAGS_OAUTH.into()),
            ("anthropic-dangerous-direct-browser-access", "true".into()),
            ("user-agent", OAUTH_USER_AGENT.into()),
            ("x-app", "cli".into()),
        ]
    } else {
        vec![
            ("x-api-key", api_key.into()),
            ("anthropic-beta", BETA_FLAGS_PLAIN.into()),
        ]
    };
    let mut out: Vec<(String, String)> = pairs
        .into_iter()
        .chain([
            ("anthropic-version", "2023-06-01".into()),
            ("content-type", "application/json".into()),
        ])
        .map(|(name, value)| (name.into(), value))
        .collect();
    for (name, value) in model_headers {
        if !out.iter().any(|(set, _)| set.eq_ignore_ascii_case(name)) {
            out.push((name.clone(), value.clone()));
        }
    }
    out
}

pub fn anthropic_thinking_for_level(
    level: &str,
    budgets: &HashMap<String, u32>,
) -> AnthropicOptions {
    let (effort, fallback) = match level {
        "" | "off" => return AnthropicOptions::default(),
        "minimal" => ("low", 256),
        "low" => ("low", 512),
        "medium" => ("medium", 1024),
        "high" => ("high", 2048),
        "xhigh" => ("max", 4096),
        "max" => ("max", 8192),
        _ => ("low", 0),
    };
    let budget = budgets.get(level).copied().unwrap_or(fallback);
    AnthropicOptions {
        thinking_enabled: true,
        thinking_effort: effort.into(),
        thinking_level: level.into(),
        thinking_budget_tokens: Some(budget).filter(|b| *b > 0),
        ..AnthropicOptions::default()
    }
}

fn supports_adaptive_thinking(model_id: &str) -> bool {
    model_id.contains("opus-4-6") || model_id.contains("opus-4.6")
}

fn cache_control(model: &Model, retention: Option<CacheRetention>) -> Option<Value> {
    let retention = retention.unwrap_or(CacheRetention::Short);
    let long_ttl = model
        .compat
        .as_ref()
        .and_then(|compat| compat.supports_anthropic_cache_ttl)
        .unwrap_or(false);
    match retention {
        CacheRetention::None => None,
        CacheRetention::Long if long_ttl || is_anthropic_host(model.base_url.as_deref()) => {
            Some(json!({"type": "ephemeral", "ttl": "1h"}))
        }
        _ => Some(json!({"type": "ephemeral"})),
    }
}

pub fn build_anthropic_body(
    model: &Model,
    context: &Context,
    options: &AnthropicOptions,
    api_key: &str,
) -> (Value, bool) {
    let is_oauth = is_oauth_token(api_key);
    let cache = cache_control(model, options.cache_retention);
    let messages = pre_transform(
        &context.messages,
        &TransformConfig {
            target_api: model.api.clone(),
            target_provider: model.provider.clone(),
            target_model_id: model.id.clone(),
            max_tool_id_len: 64,
            insert_synthetic_result: true,
            is_oauth,
            tools: context.tools.clone(),
            ..TransformConfig::default()
        },
    );
    let max_tokens = options
        .max_tokens
        .unwrap_or((model.max_tokens / 3).min(32000));
    let thinks = options.thinking_enabled && model.reasoning;
    let mut body = Map::new();
    body.insert("model".into(), json!(model.id));
    body.insert("max_tokens".into(), json!(max_tokens));
    body.insert("stream".into(), json!(true));
    if let Some(temperature) = options.temperature {
        let emits_thinking = thinks && (supports_adaptive_thinking(&model.id) || max_tokens > 1024);
        if !emits_thinking || temperature == 1.0 {
            body.insert("temperature".into(), json!(temperature));
        }
    }
    let prompt = context.system_prompt.as_deref().filter(|p| !p.is_empty());
    let system = match (is_oauth, prompt) {
        (true, Some(prompt)) => Some(format!("{OAUTH_SYSTEM_TEXT}\n\n{prompt}")),
        (true, None) => Some(OAUTH_SYSTEM_TEXT.into()),
        (false, prompt) => prompt.map(Into::into),
    };
    if let Some(text) = system {
        let mut block = json!({"type": "text", "text": text});
        if let Some(cache) = &cache {
            block["cache_control"] = cache.clone();
        }
        body.insert("system".into(), json!([block]));
    }
    body.insert(
        "messages".into(),
        Value::Array(messages_value(&messages, cache.as_ref())),
    );
    if !context.tools.is_empty() {
        let tools = context
            .tools
            .iter()
            .map(|tool| {
                let schema = match &tool.parameters {
                    Value::Null => json!({}),
                    other => other.clone(),
                };
                json!({"name": tool.name, "description": tool.description, "input_schema": schema})
            })
            .collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    if let Some(choice) = &options.tool_choice {
        let choice = match choice {
            ToolChoice::Auto => json!({"type": "auto"}),
            ToolChoice::None => json!({"type": "none"}),
            ToolChoice::Required => json!({"type": "any"}),
            ToolChoice::Function(name) => json!({"type": "tool", "name": name}),
        };
        body.insert("tool_choice".into(), choice);
    }
    if let Some(user_id) = &options.user_id {
        body.insert("metadata".into(), json!({"user_id": user_id}));
    }
    if thinks {
        insert_thinking(&mut body, model, options, max_tokens);
    }
    (Value::Object(body), is_oauth)
}

fn insert_thinking(
    body: &mut Map<String, Value>,
    model: &Model,
    options: &AnthropicOptions,
    max_tokens: u32,
) {
    let effort = if model.provider == "deepseek" {
        body.insert("thinking".into(), json!({"type": "enabled"}));
        if !options.thinking_level.is_empty() {
            Some(deepseek_effort(&options.thinking_level))
        } else {
            ["low", "high", "max"]
                .into_iter()
                .find(|e| *e == options.thinking_effort)
        }
    } else if supports_adaptive_thinking(&model.id) {
        body.insert("thinking".into(), json!({"type": "adaptive"}));
        Some(options.thinking_effort.as_str()).filter(|e| !e.is_empty())
    } else if max_tokens > 1024 {
        let budget = options
            .thinking_budget_tokens
            .unwrap_or(1024)
            .min(max_tokens - 1)
            .max(1024);
        body.insert(
            "thinking".into(),
            json!({"type": "enabled", "budget_tokens": budget}),
        );
        None
    } else {
        None
    };
    if let Some(effort) = effort {
        body.insert("output_config".into(), json!({"effort": effort}));
    }
}

fn text_block(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn image_block(image: &ImagePart) -> Value {
    json!({"type": "image", "source": {
        "type": "base64", "media_type": image.media_type, "data": image.data}})
}

fn user_content(user: &UserContent, cache: Option<&Value>) -> Value {
    match (user, cache) {
        (UserContent::Text(text), Some(cache)) => {
            json!([{"type": "text", "text": text, "cache_control": cache}])
        }
        (UserContent::Text(text), None) => json!(text),
        (UserContent::Parts(parts), cache) => parts
            .iter()
            .enumerate()
            .filter_map(|(index, part)| match part {
                ContentPart::Text(text) => {
                    let mut block = text_block(&text.text);
                    if let Some(cache) = cache.filter(|_| index == parts.len() - 1) {
                        block["cache_control"] = cache.clone();
                    }
                    Some(block)
                }
                ContentPart::Image(image) => Some(image_block(image)),
                _ => None,
            })
            .collect(),
    }
}

fn assistant_blocks(parts: &[ContentPart]) -> Vec<Value> {
    let with_tools = parts.iter().any(|p| matches!(p, ContentPart::ToolCall(_)));
    parts
        .iter()
        .filter_map(|part| match part {
            ContentPart::Text(text) => Some(text_block(&text.text)),
            ContentPart::Thinking(t) if t.signature.is_empty() => Some(text_block(&t.thinking)),
            ContentPart::Thinking(t) => {
                Some(json!({"type": "thinking", "thinking": t.thinking, "signature": t.signature}))
            }
            ContentPart::Image(image) => with_tools.then(|| image_block(image)),
            ContentPart::ToolCall(call) => {
                let input: Value = serde_json::from_str(replayable_tool_arguments(&call.arguments))
                    .unwrap_or_else(|_| json!({}));
                Some(json!({"type": "tool_use", "id": call.id, "name": call.name, "input": input}))
            }
        })
        .collect()
}

fn tool_result_block(result: &ToolResult) -> Value {
    let content = match result.parts.as_slice() {
        [ContentPart::Text(text)] => json!(text.text),
        [_, _, ..] | [ContentPart::Image(_)] => result
            .parts
            .iter()
            .filter_map(|part| match part {
                ContentPart::Text(text) => Some(text_block(&text.text)),
                ContentPart::Image(image) => Some(image_block(image)),
                _ => None,
            })
            .collect(),
        _ => json!(""),
    };
    json!({"type": "tool_result", "tool_use_id": result.tool_call_id,
           "content": content, "is_error": result.is_error})
}

fn messages_value(messages: &[Message], cache: Option<&Value>) -> Vec<Value> {
    let last_user = messages.iter().rposition(|m| matches!(m, Message::User(_)));
    let call_ids: HashSet<&str> = messages
        .iter()
        .filter_map(|m| match m {
            Message::Assistant(assistant) => Some(&assistant.parts),
            _ => None,
        })
        .flatten()
        .filter_map(|part| match part {
            ContentPart::ToolCall(call) => Some(call.id.as_str()),
            _ => None,
        })
        .collect();
    let kept = |result: &ToolResult| {
        call_ids.is_empty()
            || result.tool_call_id.is_empty()
            || call_ids.contains(result.tool_call_id.as_str())
    };
    let mut out = Vec::new();
    let mut index = 0;
    while index < messages.len() {
        match &messages[index] {
            Message::User(user) => {
                let cache = cache.filter(|_| Some(index) == last_user);
                out.push(json!({"role": "user", "content": user_content(user, cache)}));
                index += 1;
            }
            Message::Assistant(assistant) => {
                if !matches!(
                    assistant.stop_reason,
                    StopReason::Aborted | StopReason::Error
                ) {
                    let content = assistant_blocks(&assistant.parts);
                    out.push(json!({"role": "assistant", "content": content}));
                }
                index += 1;
            }
            Message::ToolResult(_) => {
                let mut results = Vec::new();
                while let Some(Message::ToolResult(result)) = messages.get(index) {
                    if kept(result) {
                        results.push(tool_result_block(result));
                    }
                    index += 1;
                }
                if !results.is_empty() {
                    out.push(json!({"role": "user", "content": results}));
                }
            }
        }
    }
    out
}
