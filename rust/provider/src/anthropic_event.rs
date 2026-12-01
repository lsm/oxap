use serde_json::{Map, Value};

use crate::chunk::{as_int, tokens};
use crate::types::{StopReason, Usage};

pub const API_ERROR_REASON: &str = "anthropic api error";
pub const EMPTY_RESPONSE_REASON: &str = "anthropic returned empty response with no content blocks";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnthropicBlockType {
    Text,
    Thinking,
    ToolUse,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnthropicDelta {
    Text(String),
    Thinking(String),
    Signature(String),
    InputJson(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnthropicEvent {
    MessageStart(Usage),
    BlockStart {
        index: i64,
        block: AnthropicBlockType,
        id: String,
        name: String,
    },
    BlockDelta {
        index: i64,
        delta: Option<AnthropicDelta>,
    },
    BlockStop(i64),
    MessageDelta {
        stop: StopReason,
        output_tokens: u64,
    },
    MessageStop,
    ApiError(String),
}

pub fn parse_anthropic_event(data: &str) -> Option<AnthropicEvent> {
    let root: Map<String, Value> = serde_json::from_str(data).ok()?;
    match root.get("type")?.as_str()? {
        "message_start" => {
            let usage = root
                .get("message")?
                .as_object()?
                .get("usage")?
                .as_object()?;
            let count = |key: &str| tokens(usage.get(key)).unwrap_or(0);
            Some(AnthropicEvent::MessageStart(Usage {
                input_tokens: count("input_tokens"),
                output_tokens: count("output_tokens"),
                cache_read_tokens: count("cache_read_input_tokens"),
                cache_write_tokens: count("cache_creation_input_tokens"),
                ..Usage::default()
            }))
        }
        "content_block_start" => block_start(&root),
        "content_block_delta" => block_delta(&root),
        "content_block_stop" => Some(AnthropicEvent::BlockStop(as_int(root.get("index"))?)),
        "message_delta" => Some(message_delta(&root)),
        "message_stop" => Some(AnthropicEvent::MessageStop),
        "error" => Some(AnthropicEvent::ApiError(error_message(&root))),
        _ => None,
    }
}

pub fn anthropic_empty_response_reason(raw_body: &str) -> String {
    if raw_body.is_empty() {
        return EMPTY_RESPONSE_REASON.to_owned();
    }
    match serde_json::from_str::<Map<String, Value>>(raw_body) {
        Ok(body) if body.get("type").and_then(Value::as_str) == Some("error") => {
            error_message(&body)
        }
        _ => format!(
            "anthropic: empty response ({} raw bytes, no SSE events)",
            raw_body.len()
        ),
    }
}

fn block_start(root: &Map<String, Value>) -> Option<AnthropicEvent> {
    let index = as_int(root.get("index"))?;
    let block = root.get("content_block")?.as_object()?;
    let kind = match block.get("type")?.as_str()? {
        "text" => AnthropicBlockType::Text,
        "thinking" => AnthropicBlockType::Thinking,
        "tool_use" => AnthropicBlockType::ToolUse,
        _ => return None,
    };
    let member = |key: &str| match kind {
        AnthropicBlockType::ToolUse => block
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        _ => String::new(),
    };
    Some(AnthropicEvent::BlockStart {
        index,
        block: kind,
        id: member("id"),
        name: member("name"),
    })
}

fn block_delta(root: &Map<String, Value>) -> Option<AnthropicEvent> {
    let index = as_int(root.get("index"))?;
    let delta = root.get("delta")?.as_object()?;
    let (wrap, key): (fn(String) -> AnthropicDelta, &str) = match delta.get("type")?.as_str()? {
        "text_delta" => (AnthropicDelta::Text, "text"),
        "thinking_delta" => (AnthropicDelta::Thinking, "thinking"),
        "signature_delta" => (AnthropicDelta::Signature, "signature"),
        "input_json_delta" => (AnthropicDelta::InputJson, "partial_json"),
        _ => return Some(AnthropicEvent::BlockDelta { index, delta: None }),
    };
    let delta = delta
        .get(key)
        .and_then(Value::as_str)
        .map(|value| wrap(value.to_owned()));
    Some(AnthropicEvent::BlockDelta { index, delta })
}

fn message_delta(root: &Map<String, Value>) -> AnthropicEvent {
    let reason = root
        .get("delta")
        .and_then(Value::as_object)
        .and_then(|delta| delta.get("stop_reason"))
        .and_then(Value::as_str);
    let stop = match reason {
        Some("max_tokens") => StopReason::Length,
        Some("tool_use") => StopReason::ToolUse,
        _ => StopReason::Stop,
    };
    let output_tokens = root
        .get("usage")
        .and_then(Value::as_object)
        .and_then(|usage| tokens(usage.get("output_tokens")))
        .unwrap_or(0);
    AnthropicEvent::MessageDelta {
        stop,
        output_tokens,
    }
}

fn error_message(root: &Map<String, Value>) -> String {
    root.get("error")
        .and_then(Value::as_object)
        .and_then(|holder| holder.get("message"))
        .and_then(Value::as_str)
        .unwrap_or(API_ERROR_REASON)
        .to_owned()
}
