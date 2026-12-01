use serde_json::{json, Map, Value};

use crate::{
    is_command_code_model, is_deepseek_model, merge_compat, ContentPart, Context, ImagePart,
    MergedCompat, Message, Model, StreamOptions, ToolChoice, UserContent,
};

pub fn build_openai_body(model: &Model, context: &Context, options: &StreamOptions) -> Value {
    let merged = merge_compat(model);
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

fn deepseek_effort(effort: &str) -> &'static str {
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
fn messages_value(context: &Context, model: &Model, merged: &MergedCompat) -> Vec<Value> {
    let last_user = if is_openrouter_anthropic(model) {
        context
            .messages
            .iter()
            .rposition(|m| matches!(m, Message::User(_)))
    } else {
        None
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
    for (index, message) in context.messages.iter().enumerate() {
        if let Message::User(user) = message {
            out.push(user_message(user, Some(index) == last_user));
        }
    }
    out
}
