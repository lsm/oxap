use oxap_adapter::TranscriptItem;
use oxap_provider::{
    AssistantContent, ContentPart, Message, Model, StopReason, TextPart, ToolCall, ToolResult,
    UserContent,
};
use serde_json::Value;

use crate::saved::{saved_message, saved_parts};
use crate::transcript;

#[derive(Default)]
pub(crate) struct Replay {
    pub(crate) items: Vec<TranscriptItem>,
    pub(crate) messages: Vec<(i64, Message)>,
    role: String,
    text: String,
    results: Vec<(String, usize, bool)>,
}

impl Replay {
    pub(crate) fn apply(&mut self, offset: u64, record: &Value) {
        if let Some(message) = record.get("message") {
            let Some(message) = legacy(message) else {
                return;
            };
            self.push(offset, 0, &message);
        }
        let event = &record["event"];
        let field = |key: &str| event[key].as_str().unwrap_or_default();
        match field("type") {
            "compaction_end" if field("outcome") == "completed" && !field("text").is_empty() => {
                self.items.push(TranscriptItem {
                    offset,
                    compaction: transcript::summary_of(field("text")).into(),
                    ..TranscriptItem::default()
                });
            }
            "message_start" => {
                self.role = field("role").into();
                self.text.clear();
            }
            "text_delta" if self.role == "assistant" => self.text.push_str(field("delta")),
            "message_end" => {
                let at_ms = event["at_ms"].as_i64().unwrap_or_default();
                match (field("role"), self.ended(event)) {
                    ("tool_result", Some(result)) => {
                        self.remember(field("tool_call_id"), offset, at_ms, result, true);
                    }
                    (_, Some(message)) => self.push(offset, at_ms, &message),
                    _ => {}
                }
                self.role.clear();
                self.text.clear();
            }
            "tool_execution_end" => {
                let result = Message::ToolResult(ToolResult {
                    tool_call_id: field("tool_call_id").into(),
                    tool_name: field("tool_name").into(),
                    parts: vec![text(field("result_json"))],
                    is_error: event["is_error"].as_bool().unwrap_or_default(),
                    ..ToolResult::default()
                });
                self.remember(field("tool_call_id"), offset, 0, result, false);
            }
            _ => {}
        }
    }

    fn ended(&self, event: &Value) -> Option<Message> {
        let field = |key: &str| event[key].as_str().unwrap_or_default();
        if field("role") != "assistant" || !field("content_json").is_empty() {
            return saved_message(event, &Model::default()).ok().flatten();
        }
        let parts = match (
            field("tool_calls_json"),
            field("tool_call_id"),
            field("text"),
        ) {
            ("", "", "") if self.text.is_empty() => return None,
            ("", "", "") => vec![text(&self.text)],
            ("", "", said) => vec![text(said)],
            ("", id, _) => vec![ContentPart::ToolCall(ToolCall {
                id: id.into(),
                name: field("tool_name").into(),
                arguments: field("args_json").into(),
                thought_signature: None,
            })],
            (calls, ..) => saved_parts(calls).ok()?,
        };
        Some(assistant(parts))
    }

    fn remember(&mut self, id: &str, offset: u64, at_ms: i64, result: Message, ended: bool) {
        let known = self
            .results
            .iter_mut()
            .find(|(seen, ..)| !id.is_empty() && seen == id);
        if let Some((_, index, by_message_end)) = known {
            if ended && !*by_message_end {
                self.items[*index].message = Some(transcript::wire(&result));
                *by_message_end = true;
            }
            return;
        }
        self.results.push((id.into(), self.items.len(), ended));
        self.push(offset, at_ms, &result);
    }

    fn push(&mut self, offset: u64, at_ms: i64, message: &Message) {
        self.messages.push((at_ms, message.clone()));
        self.items.push(TranscriptItem {
            offset,
            at_ms,
            message: Some(transcript::wire(message)),
            ..TranscriptItem::default()
        });
    }
}

fn legacy(message: &Value) -> Option<Message> {
    let field = |key: &str| message[key].as_str().unwrap_or_default();
    Some(match message["role"].as_str()? {
        "user" => Message::User(UserContent::Text(field("text").into())),
        "assistant" => assistant(vec![text(field("text"))]),
        "tool_result" => Message::ToolResult(ToolResult {
            tool_call_id: field("tool_call_id").into(),
            tool_name: field("tool_name").into(),
            parts: vec![text(field("text"))],
            is_error: message["is_error"].as_bool().unwrap_or_default(),
            ..ToolResult::default()
        }),
        _ => return None,
    })
}

fn assistant(parts: Vec<ContentPart>) -> Message {
    Message::Assistant(AssistantContent {
        parts,
        stop_reason: StopReason::Stop,
        api: String::new(),
        provider: String::new(),
        model: String::new(),
    })
}

fn text(text: &str) -> ContentPart {
    ContentPart::Text(TextPart { text: text.into() })
}
