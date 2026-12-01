use std::collections::HashSet;

use serde_json::{json, Map, Value};

use crate::{
    is_command_code_model, is_deepseek_model, is_openai_host, is_transparent_openai_proxy,
    merge_compat, pre_transform, AssistantContent, ContentPart, Context, ImagePart, MergedCompat,
    Message, Model, StopReason, StreamOptions, ToolCall, ToolChoice, ToolResult, TransformConfig,
    UserContent,
};

pub fn build_openai_body(model: &Model, context: &Context, options: &StreamOptions) -> Value {
    let merged = merge_compat(model);
    let transformed = pre_transform(
        &context.messages,
        &TransformConfig {
            target_api: model.api.clone(),
            target_provider: model.provider.clone(),
            target_model_id: model.id.clone(),
            max_tool_id_len: max_tool_id_len(model),
            mistral_tool_ids: merged.requires_mistral_tool_ids,
            insert_synthetic_result: true,
            tools: context.tools.clone(),
            ..TransformConfig::default()
        },
    );
    let context = &Context {
        messages: transformed,
        ..context.clone()
    };
    let mut body = Map::new();
    body.insert("model".into(), json!(model.id));
    body.insert(
        "messages".into(),
        Value::Array(messages_value(context, model, &merged)),
    );
    body.insert("stream".into(), json!(true));
    if merged.supports_usage_in_streaming {
        body.insert("stream_options".into(), json!({"include_usage": true}));
    }
    body.insert(
        merged.max_tokens_field.clone(),
        json!(options.max_tokens.unwrap_or(model.max_tokens)),
    );
    if let Some(temperature) = options.temperature {
        if model.provider != "kimi" || temperature == 1.0 {
            body.insert("temperature".into(), json!(temperature));
        }
    }
    if let Some(effort) = options
        .reasoning_effort
        .as_deref()
        .filter(|e| !e.is_empty())
    {
        if model.reasoning && merged.supports_reasoning_effort {
            let effort = if is_command_code_model(model) {
                command_code_effort(&model.id, effort)
            } else if is_deepseek_model(model) {
                deepseek_effort(effort)
            } else {
                effort
            };
            body.insert("reasoning_effort".into(), json!(effort));
        }
    }
    if !context.tools.is_empty() {
        let tools = context
            .tools
            .iter()
            .map(|tool| {
                let parameters = match &tool.parameters {
                    Value::Null => json!({}),
                    other => other.clone(),
                };
                let mut function = json!({
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": parameters,
                });
                if merged.supports_strict_mode {
                    function["strict"] = json!(true);
                }
                json!({"type": "function", "function": function})
            })
            .collect();
        body.insert("tools".into(), Value::Array(tools));
        if let Some(choice) = &options.tool_choice {
            body.insert("tool_choice".into(), tool_choice_value(choice));
        }
    }
    if merged.supports_store {
        body.insert("store".into(), json!(false));
    }
    Value::Object(body)
}

fn max_tool_id_len(model: &Model) -> usize {
    if is_openai_host(model.base_url.as_deref()) || is_transparent_openai_proxy(model) {
        40
    } else {
        0
    }
}

fn tool_choice_value(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Auto => json!("auto"),
        ToolChoice::None => json!("none"),
        ToolChoice::Required => json!("required"),
        ToolChoice::Function(name) => json!({"type": "function", "function": {"name": name}}),
    }
}

fn command_code_effort<'a>(model_id: &str, effort: &'a str) -> &'a str {
    match effort {
        "off" | "none" => "off",
        _ if model_id.to_lowercase().starts_with("deepseek/") => deepseek_effort(effort),
        "minimal" | "low" => "low",
        "medium" => "medium",
        _ => "high",
    }
}

pub(crate) fn deepseek_effort(effort: &str) -> &'static str {
    match effort {
        "minimal" | "low" => "low",
        "max" | "ultra" => "max",
        _ => "high",
    }
}

fn is_openrouter_anthropic(model: &Model) -> bool {
    model
        .base_url
        .as_deref()
        .is_some_and(|url| url.contains("openrouter"))
        && model.id.starts_with("anthropic/")
}

fn text_part(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn cached_text_part(text: &str) -> Value {
    json!({"type": "text", "text": text, "cache_control": {"type": "ephemeral"}})
}

fn image_url_part(image: &ImagePart) -> Value {
    json!({"type": "image_url", "image_url": {"url": image.data_url()}})
}

fn user_message(user: &UserContent, is_last: bool) -> Value {
    let content = match user {
        UserContent::Text(text) if is_last => json!([cached_text_part(text)]),
        UserContent::Text(text) => json!(text),
        UserContent::Parts(parts)
            if !is_last && !parts.iter().any(|p| matches!(p, ContentPart::Image(_))) =>
        {
            let texts: Vec<&str> = parts
                .iter()
                .filter_map(|part| match part {
                    ContentPart::Text(text) => Some(text.text.as_str()),
                    _ => None,
                })
                .collect();
            json!(texts.join("\n"))
        }
        UserContent::Parts(parts) => parts
            .iter()
            .enumerate()
            .filter_map(|(index, part)| match part {
                ContentPart::Text(text) if is_last && index == parts.len() - 1 => {
                    Some(cached_text_part(&text.text))
                }
                ContentPart::Text(text) => Some(text_part(&text.text)),
                ContentPart::Image(image) => Some(image_url_part(image)),
                _ => None,
            })
            .collect(),
    };
    json!({"role": "user", "content": content})
}

pub(crate) fn is_visible(text: &str) -> bool {
    !text.trim_matches([' ', '\t', '\r', '\n']).is_empty()
}

fn visible_texts(parts: &[ContentPart]) -> Vec<&str> {
    parts
        .iter()
        .filter_map(|part| match part {
            ContentPart::Text(text) if is_visible(&text.text) => Some(text.text.as_str()),
            _ => None,
        })
        .collect()
}

fn visible_thinkings(parts: &[ContentPart]) -> Vec<&str> {
    parts
        .iter()
        .filter_map(|part| match part {
            ContentPart::Thinking(t) if is_visible(&t.thinking) => Some(t.thinking.as_str()),
            _ => None,
        })
        .collect()
}

fn reasoning_field_name(parts: &[ContentPart]) -> &str {
    match parts.iter().find_map(|part| match part {
        ContentPart::Thinking(t) => Some(t.signature.as_str()),
        _ => None,
    }) {
        Some(signature) if !signature.is_empty() => signature,
        _ => "reasoning_content",
    }
}

fn text_part_array(texts: &[&str]) -> Value {
    texts.iter().map(|text| text_part(text)).collect()
}

fn assistant_content(
    assistant: &AssistantContent,
    model: &Model,
    merged: &MergedCompat,
    thinkings: &[&str],
) -> Value {
    let texts = visible_texts(&assistant.parts);
    let as_text = merged.requires_thinking_as_text;
    if !texts.is_empty() && model.provider == "github-copilot" {
        json!(texts.concat())
    } else if !texts.is_empty() && as_text {
        text_part_array(&[thinkings, &texts].concat())
    } else if !texts.is_empty() {
        text_part_array(&texts)
    } else if as_text && !thinkings.is_empty() {
        text_part_array(thinkings)
    } else if as_text || !thinkings.is_empty() {
        json!("")
    } else {
        Value::Null
    }
}

fn assistant_message(
    assistant: &AssistantContent,
    model: &Model,
    merged: &MergedCompat,
) -> Option<Value> {
    let thinkings = visible_thinkings(&assistant.parts);
    let calls: Vec<&ToolCall> = assistant
        .parts
        .iter()
        .filter_map(|part| match part {
            ContentPart::ToolCall(call) => Some(call),
            _ => None,
        })
        .collect();
    if visible_texts(&assistant.parts).is_empty() && thinkings.is_empty() && calls.is_empty() {
        return None;
    }
    let mut out = json!({
        "role": "assistant",
        "content": assistant_content(assistant, model, merged, &thinkings),
    });
    if !thinkings.is_empty() && !merged.requires_thinking_as_text {
        out[reasoning_field_name(&assistant.parts)] = json!(thinkings.join("\n"));
    }
    if !calls.is_empty() {
        out["tool_calls"] = calls
            .iter()
            .map(|call| {
                json!({"id": call.id, "type": "function",
                       "function": {"name": call.name, "arguments": call.arguments}})
            })
            .collect();
        if calls.iter().any(|call| call.thought_signature.is_some()) {
            out["reasoning_details"] = calls
                .iter()
                .filter_map(|call| call.thought_signature.as_deref())
                .filter(|signature| !signature.is_empty())
                .map(|signature| {
                    serde_json::from_str(signature).unwrap_or_else(|_| json!(signature))
                })
                .collect();
        }
    }
    Some(out)
}

fn empty_assistant() -> Value {
    json!({"role": "assistant", "content": ""})
}

fn tool_result_run(
    results: &[&ToolResult],
    merged: &MergedCompat,
    prev_role: &mut &'static str,
) -> Vec<Value> {
    let mut out = Vec::new();
    let mut images = Vec::new();
    for result in results {
        if merged.requires_assistant_after_tool_result && *prev_role == "tool" {
            out.push(empty_assistant());
        }
        let mut texts = Vec::new();
        for part in &result.parts {
            match part {
                ContentPart::Text(text) => texts.push(text.text.as_str()),
                ContentPart::Image(image) => images.push(image),
                _ => {}
            }
        }
        let mut content = texts.join("\n");
        if content.is_empty()
            && result
                .parts
                .iter()
                .any(|p| matches!(p, ContentPart::Image(_)))
        {
            content = "(see attached image)".into();
        }
        let mut message = json!({"role": "tool", "tool_call_id": result.tool_call_id});
        if merged.requires_tool_result_name {
            message["name"] = json!(result.tool_name);
        }
        message["content"] = json!(content);
        out.push(message);
        *prev_role = "tool";
    }
    if images.is_empty() {
        return out;
    }
    if merged.requires_assistant_after_tool_result {
        out.push(empty_assistant());
    }
    let parts: Vec<Value> = images.into_iter().map(image_url_part).collect();
    out.push(json!({"role": "user", "content": parts}));
    *prev_role = "user";
    out
}

fn messages_value(context: &Context, model: &Model, merged: &MergedCompat) -> Vec<Value> {
    let last_user = if is_openrouter_anthropic(model) {
        context
            .messages
            .iter()
            .rposition(|m| matches!(m, Message::User(_)))
    } else {
        None
    };
    let call_ids: HashSet<&str> = context
        .messages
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
    if let Some(prompt) = &context.system_prompt {
        let role = if model.reasoning && merged.supports_developer_role {
            "developer"
        } else {
            "system"
        };
        out.push(json!({"role": role, "content": prompt}));
    }
    let mut prev_role = "";
    let mut index = 0;
    while index < context.messages.len() {
        match &context.messages[index] {
            Message::User(user) => {
                out.push(user_message(user, Some(index) == last_user));
                prev_role = "user";
                index += 1;
            }
            Message::Assistant(assistant) => {
                if !matches!(
                    assistant.stop_reason,
                    StopReason::Aborted | StopReason::Error
                ) {
                    if let Some(message) = assistant_message(assistant, model, merged) {
                        out.push(message);
                        prev_role = "assistant";
                    }
                }
                index += 1;
            }
            Message::ToolResult(_) => {
                let mut run = Vec::new();
                while let Some(Message::ToolResult(result)) = context.messages.get(index) {
                    if kept(result) {
                        run.push(result);
                    }
                    index += 1;
                }
                out.extend(tool_result_run(&run, merged, &mut prev_role));
            }
        }
    }
    out
}
