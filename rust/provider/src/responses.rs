use std::collections::HashSet;

use oxap_provider_catalog::Catalog;
use serde_json::{json, Map, Value};

use crate::{
    is_openai_host, is_transparent_openai_proxy, pre_transform, replayable_tool_arguments,
    CacheRetention, ContentPart, Context, ImagePart, Message, Model, StopReason, TransformConfig,
    UserContent,
};

pub const OPENAI_RESPONSES_API: &str = "openai-responses";
pub const OPENAI_CODEX_RESPONSES_API: &str = "openai-codex-responses";
pub const DEFAULT_CODEX_INSTRUCTIONS: &str = "You are a helpful coding assistant.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceTier {
    Default,
    Flex,
    Priority,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResponsesOptions {
    pub max_tokens: Option<u32>,
    pub reasoning_enabled: bool,
    pub reasoning_effort: Option<String>,
    pub reasoning_summary: Option<String>,
    pub service_tier: Option<ServiceTier>,
    pub cache_retention: Option<CacheRetention>,
    pub session_id: Option<String>,
}

impl Default for ResponsesOptions {
    fn default() -> Self {
        ResponsesOptions {
            max_tokens: None,
            reasoning_enabled: true,
            reasoning_effort: None,
            reasoning_summary: None,
            service_tier: None,
            cache_retention: None,
            session_id: None,
        }
    }
}

fn present(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}

pub fn build_responses_body(model: &Model, context: &Context, options: &ResponsesOptions) -> Value {
    let openai_host = is_openai_host(model.base_url.as_deref());
    let proxy = is_transparent_openai_proxy(model);
    let codex = model.api == OPENAI_CODEX_RESPONSES_API;
    let compat = model.compat.clone().unwrap_or_default();
    let reasoning =
        model.reasoning && (openai_host || codex || compat.supports_reasoning_effort == Some(true));
    let prompt_role = if reasoning { "developer" } else { "system" };
    let messages = pre_transform(
        &context.messages,
        &TransformConfig {
            target_api: model.api.clone(),
            target_provider: model.provider.clone(),
            target_model_id: model.id.clone(),
            max_tool_id_len: if openai_host || proxy { 40 } else { 0 },
            insert_synthetic_result: true,
            tools: context.tools.clone(),
            ..TransformConfig::default()
        },
    );
    let system_prompt = present(&context.system_prompt);

    let mut body = Map::new();
    body.insert("model".into(), json!(model.id));
    if codex {
        let instructions = system_prompt.unwrap_or(DEFAULT_CODEX_INSTRUCTIONS);
        body.insert("instructions".into(), json!(instructions));
    }
    if !context.tools.is_empty() {
        let strict = compat
            .supports_strict_mode
            .unwrap_or(codex || openai_host || proxy);
        let tools = context
            .tools
            .iter()
            .map(|tool| {
                let parameters = match &tool.parameters {
                    Value::Null => json!({}),
                    other => other.clone(),
                };
                let mut value = json!({
                    "type": "function",
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": parameters,
                });
                if strict {
                    value["strict"] = json!(false);
                }
                value
            })
            .collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    body.insert("stream".into(), json!(true));
    if !codex {
        let limit = options.max_tokens.unwrap_or(model.max_tokens);
        body.insert("max_output_tokens".into(), json!(limit));
    }
    if reasoning {
        let mut settings = Map::new();
        if let Some(effort) = reasoning_effort(options) {
            settings.insert("effort".into(), json!(effort));
        }
        let summary = present(&options.reasoning_summary).unwrap_or("auto");
        settings.insert("summary".into(), json!(summary));
        body.insert("reasoning".into(), Value::Object(settings));
        body.insert("include".into(), json!(["reasoning.encrypted_content"]));
    }
    if openai_host || compat.supports_store == Some(true) || codex {
        body.insert("store".into(), json!(false));
    }
    if let Some(tier) = options.service_tier {
        let tier = match tier {
            ServiceTier::Default => "default",
            ServiceTier::Flex => "flex",
            ServiceTier::Priority => "priority",
        };
        body.insert("service_tier".into(), json!(tier));
    }
    let retention = options.cache_retention;
    if let Some(session_id) = present(&options.session_id) {
        if retention.is_some_and(|retention| retention != CacheRetention::None) {
            body.insert("prompt_cache_key".into(), json!(session_id));
        }
    }
    if retention == Some(CacheRetention::Long) && (openai_host || proxy) {
        body.insert("prompt_cache_retention".into(), json!("24h"));
    }

    let mut input = Vec::new();
    if let (false, Some(prompt)) = (codex, system_prompt) {
        input.push(json!({"role": prompt_role, "content": prompt}));
    }
    if model.name.starts_with("gpt-5") && !options.reasoning_enabled {
        input.push(json!({"role": prompt_role, "content": "# Juice: 0 !important"}));
    }
    let call_ids: HashSet<&str> = messages
        .iter()
        .filter_map(|message| match message {
            Message::Assistant(assistant) => Some(&assistant.parts),
            _ => None,
        })
        .flatten()
        .filter_map(|part| match part {
            ContentPart::ToolCall(call) => Some(call.id.as_str()),
            _ => None,
        })
        .collect();
    for message in &messages {
        match message {
            Message::User(user) => input.push(user_item(user)),
            Message::Assistant(assistant)
                if !matches!(
                    assistant.stop_reason,
                    StopReason::Aborted | StopReason::Error
                ) =>
            {
                for part in &assistant.parts {
                    match part {
                        ContentPart::Text(text) => input.push(
                            json!({"type": "message", "role": "assistant", "content": text.text}),
                        ),
                        ContentPart::ToolCall(call) => input.push(json!({
                            "type": "function_call",
                            "call_id": call.id,
                            "name": call.name,
                            "arguments": replayable_tool_arguments(&call.arguments),
                        })),
                        _ => {}
                    }
                }
            }
            Message::Assistant(_) => {}
            Message::ToolResult(result)
                if call_ids.is_empty()
                    || result.tool_call_id.is_empty()
                    || call_ids.contains(result.tool_call_id.as_str()) =>
            {
                let output: Vec<&str> = result
                    .parts
                    .iter()
                    .filter_map(|part| match part {
                        ContentPart::Text(text) => Some(text.text.as_str()),
                        _ => None,
                    })
                    .collect();
                input.push(json!({
                    "type": "function_call_output",
                    "call_id": result.tool_call_id,
                    "output": output.join("\n"),
                }));
                for part in &result.parts {
                    if let ContentPart::Image(image) = part {
                        input.push(json!({"type": "message", "role": "user",
                                          "content": [input_image(image)]}));
                    }
                }
            }
            Message::ToolResult(_) => {}
        }
    }
    body.insert("input".into(), Value::Array(input));
    Value::Object(body)
}

fn reasoning_effort(options: &ResponsesOptions) -> Option<&str> {
    let effort = present(&options.reasoning_effort);
    if effort == Some("none") {
        return Some("none");
    }
    if !options.reasoning_enabled {
        return None;
    }
    match effort {
        None => Some("medium"),
        Some("off") => None,
        Some("minimal") => Some("low"),
        other => other,
    }
}

pub(crate) fn input_image(image: &ImagePart) -> Value {
    json!({"type": "input_image", "image_url": image.data_url()})
}

pub(crate) fn user_item(user: &UserContent) -> Value {
    let content = match user {
        UserContent::Text(text) => json!(text),
        UserContent::Parts(parts) => parts
            .iter()
            .filter_map(|part| match part {
                ContentPart::Text(text) => Some(json!({"type": "input_text", "text": text.text})),
                ContentPart::Image(image) => Some(input_image(image)),
                _ => None,
            })
            .collect(),
    };
    json!({"type": "message", "role": "user", "content": content})
}

pub fn responses_request_url(model: &Model) -> Option<String> {
    let wire = if model.api == OPENAI_CODEX_RESPONSES_API {
        OPENAI_CODEX_RESPONSES_API
    } else {
        OPENAI_RESPONSES_API
    };
    let base = model.base_url.as_deref().unwrap_or_default();
    Catalog::embedded().model_request_url(&model.provider, wire, base)
}

pub fn build_responses_headers(
    model: &Model,
    api_key: &str,
    conversation_id: Option<&str>,
    model_headers: &[(String, String)],
    client_user_agent: &str,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if !api_key.is_empty() {
        out.push(("authorization".to_owned(), format!("Bearer {api_key}")));
    }
    out.push(("content-type".to_owned(), "application/json".to_owned()));
    if let Some(header) = Catalog::embedded().session_header(&model.provider, OPENAI_RESPONSES_API)
    {
        if let Some(id) = conversation_id {
            out.push((header.to_owned(), id.to_owned()));
        }
        out.push(("user-agent".to_owned(), client_user_agent.to_owned()));
    }
    for (name, value) in model_headers {
        if !out.iter().any(|(set, _)| set.eq_ignore_ascii_case(name)) {
            out.push((name.clone(), value.clone()));
        }
    }
    out
}
