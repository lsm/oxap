use std::collections::{HashMap, HashSet};

use crate::request::is_visible;
use crate::{
    AssistantContent, ContentPart, Message, StopReason, TextPart, Tool, ToolCall, ToolResult,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TransformConfig {
    pub target_api: String,
    pub target_provider: String,
    pub target_model_id: String,
    pub max_tool_id_len: usize,
    pub mistral_tool_ids: bool,
    pub insert_synthetic_result: bool,
    pub is_oauth: bool,
    pub tools: Vec<Tool>,
}

fn is_same_model(assistant: &AssistantContent, config: &TransformConfig) -> bool {
    !config.target_api.is_empty()
        && !config.target_provider.is_empty()
        && !config.target_model_id.is_empty()
        && assistant.api == config.target_api
        && assistant.provider == config.target_provider
        && assistant.model == config.target_model_id
}

pub fn normalize_tool_id(id: &str, max_len: usize) -> String {
    let effective = id.split('|').next().unwrap_or_default().as_bytes();
    let limit = if max_len > 0 {
        max_len
    } else {
        effective.len()
    };
    effective[..effective.len().min(limit)]
        .iter()
        .map(|&b| {
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
                b as char
            } else {
                '_'
            }
        })
        .collect()
}

const MISTRAL_ID_CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

pub fn mistral_tool_id(source_id: &str) -> String {
    let hash = source_id.bytes().fold(0u64, |hash, b| {
        hash.wrapping_mul(31).wrapping_add(u64::from(b))
    });
    (0..9)
        .map(|i| {
            let index = ((hash >> (i * 6)) & 0x3F) as usize % MISTRAL_ID_CHARS.len();
            MISTRAL_ID_CHARS[index] as char
        })
        .collect()
}

pub fn from_claude_code_name(name: &str, tools: &[Tool]) -> String {
    let folded = |s: &str| s.chars().flat_map(char::to_lowercase).collect::<String>();
    let wanted = folded(name);
    tools
        .iter()
        .find(|tool| folded(&tool.name) == wanted)
        .map_or_else(|| name.to_string(), |tool| tool.name.clone())
}

fn tool_id_map(messages: &[Message], config: &TransformConfig) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for message in messages {
        let Message::Assistant(assistant) = message else {
            continue;
        };
        for part in &assistant.parts {
            let ContentPart::ToolCall(call) = part else {
                continue;
            };
            if config.max_tool_id_len > 0 || config.mistral_tool_ids || call.id.contains('|') {
                let normalized = if config.mistral_tool_ids {
                    mistral_tool_id(&call.id)
                } else {
                    normalize_tool_id(&call.id, config.max_tool_id_len)
                };
                map.insert(call.id.clone(), normalized);
            }
        }
    }
    map
}

fn rewrite_assistant(
    assistant: &AssistantContent,
    config: &TransformConfig,
    ids: &HashMap<String, String>,
    pending: &mut Vec<(String, String)>,
) -> AssistantContent {
    let same_model = is_same_model(assistant, config);
    let mut parts = Vec::new();
    for part in &assistant.parts {
        match part {
            ContentPart::Thinking(thinking) if same_model && !thinking.signature.is_empty() => {
                parts.push(part.clone());
            }
            ContentPart::Thinking(thinking) if !is_visible(&thinking.thinking) => {}
            ContentPart::Thinking(_) if same_model => parts.push(part.clone()),
            ContentPart::Thinking(thinking) => parts.push(ContentPart::Text(TextPart {
                text: thinking.thinking.clone(),
            })),
            ContentPart::ToolCall(call) => {
                let id = ids.get(&call.id).unwrap_or(&call.id).clone();
                let name = if config.is_oauth {
                    from_claude_code_name(&call.name, &config.tools)
                } else {
                    call.name.clone()
                };
                pending.push((id.clone(), name.clone()));
                parts.push(ContentPart::ToolCall(ToolCall {
                    id,
                    name,
                    arguments: call.arguments.clone(),
                    thought_signature: call.thought_signature.clone().filter(|_| same_model),
                }));
            }
            _ => parts.push(part.clone()),
        }
    }
    AssistantContent {
        parts,
        ..assistant.clone()
    }
}

fn flush(
    out: &mut Vec<Message>,
    pending: &mut Vec<(String, String)>,
    answered: &mut HashSet<String>,
    config: &TransformConfig,
) {
    if !config.insert_synthetic_result {
        return;
    }
    for (id, name) in pending.drain(..) {
        if !answered.contains(&id) {
            out.push(Message::ToolResult(ToolResult {
                tool_call_id: id,
                tool_name: name,
                parts: vec![ContentPart::Text(TextPart {
                    text: "No result provided".into(),
                })],
                is_error: true,
                ..ToolResult::default()
            }));
        }
    }
    answered.clear();
}

pub fn pre_transform(messages: &[Message], config: &TransformConfig) -> Vec<Message> {
    let ids = tool_id_map(messages, config);
    let mut pending = Vec::new();
    let mut answered = HashSet::new();
    let mut out = Vec::new();
    for message in messages {
        match message {
            Message::Assistant(assistant) => {
                flush(&mut out, &mut pending, &mut answered, config);
                if matches!(
                    assistant.stop_reason,
                    StopReason::Aborted | StopReason::Error
                ) {
                    continue;
                }
                let rebuilt = rewrite_assistant(assistant, config, &ids, &mut pending);
                out.push(Message::Assistant(rebuilt));
            }
            Message::ToolResult(result) => {
                let id = ids
                    .get(&result.tool_call_id)
                    .unwrap_or(&result.tool_call_id);
                answered.insert(id.clone());
                out.push(Message::ToolResult(ToolResult {
                    tool_call_id: id.clone(),
                    ..result.clone()
                }));
            }
            Message::User(_) => {
                flush(&mut out, &mut pending, &mut answered, config);
                out.push(message.clone());
            }
        }
    }
    flush(&mut out, &mut pending, &mut answered, config);
    out
}
