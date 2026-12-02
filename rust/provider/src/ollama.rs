use std::collections::HashSet;

use serde_json::{json, Map, Value};

use crate::{ContentPart, Context, Message, Model, StopReason, StreamOptions, UserContent};

pub fn build_ollama_body(model: &Model, context: &Context, options: &StreamOptions) -> Value {
    let call_ids = tool_call_ids(&context.messages);

    let mut messages = Vec::new();
    if let Some(prompt) = &context.system_prompt {
        messages.push(json!({"role": "system", "content": prompt}));
    }
    for message in &context.messages {
        if skips(message, &call_ids) {
            continue;
        }
        messages.push(message_value(message));
    }

    let mut body = Map::new();
    body.insert("model".into(), json!(model.id));
    body.insert("stream".into(), json!(true));
    body.insert("messages".into(), Value::Array(messages));
    if !context.tools.is_empty() {
        let tools = context
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.parameters,
                    },
                })
            })
            .collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    let mut settings = Map::new();
    if let Some(temperature) = options.temperature {
        settings.insert("temperature".into(), json!(temperature));
    }
    settings.insert(
        "num_predict".into(),
        json!(options.max_tokens.unwrap_or(model.max_tokens)),
    );
    body.insert("options".into(), Value::Object(settings));
    Value::Object(body)
}

pub(crate) fn tool_call_ids(messages: &[Message]) -> HashSet<&str> {
    messages
        .iter()
        .filter_map(|message| match message {
            Message::Assistant(assistant) => Some(assistant.parts.iter()),
            _ => None,
        })
        .flatten()
        .filter_map(|part| match part {
            ContentPart::ToolCall(call) => Some(call.id.as_str()),
            _ => None,
        })
        .collect()
}

pub fn replayable_tool_arguments(arguments: &str) -> &str {
    let trimmed = arguments.trim_matches([' ', '\t', '\r', '\n']);
    if !trimmed.starts_with('{') || serde_json::from_str::<Value>(trimmed).is_err() {
        return "{}";
    }
    arguments
}

pub(crate) fn skips(message: &Message, call_ids: &HashSet<&str>) -> bool {
    match message {
        Message::Assistant(assistant) => {
            matches!(
                assistant.stop_reason,
                StopReason::Aborted | StopReason::Error
            )
        }
        Message::ToolResult(result) => {
            !call_ids.is_empty()
                && !result.tool_call_id.is_empty()
                && !call_ids.contains(result.tool_call_id.as_str())
        }
        Message::User(_) => false,
    }
}

fn message_value(message: &Message) -> Value {
    let (role, parts): (&str, &[ContentPart]) = match message {
        Message::User(UserContent::Text(text)) => {
            return json!({"role": "user", "content": text});
        }
        Message::User(UserContent::Parts(parts)) => ("user", parts),
        Message::Assistant(assistant) => ("assistant", &assistant.parts),
        Message::ToolResult(result) => ("tool", &result.parts),
    };
    let mut content = String::new();
    for part in parts {
        let text = match (part, role) {
            (ContentPart::Text(text), _) => &text.text,
            (ContentPart::Thinking(thinking), "assistant") => &thinking.thinking,
            _ => continue,
        };
        if !content.is_empty() {
            content.push('\n');
        }
        content.push_str(text);
    }
    let mut value = Map::new();
    value.insert("role".into(), json!(role));
    value.insert("content".into(), json!(content));
    if role == "assistant" {
        let calls: Vec<Value> = parts
            .iter()
            .filter_map(|part| match part {
                ContentPart::ToolCall(call) => Some(json!({
                    "id": call.id,
                    "type": "function",
                    "function": {
                        "name": call.name,
                        "arguments": replayable_tool_arguments(&call.arguments),
                    },
                })),
                _ => None,
            })
            .collect();
        if !calls.is_empty() {
            value.insert("tool_calls".into(), Value::Array(calls));
        }
    } else {
        let images: Vec<Value> = parts
            .iter()
            .filter_map(|part| match part {
                ContentPart::Image(image) => Some(json!(image.data)),
                _ => None,
            })
            .collect();
        if !images.is_empty() {
            value.insert("images".into(), Value::Array(images));
        }
    }
    Value::Object(value)
}
