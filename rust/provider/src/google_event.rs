use std::collections::HashMap;

use serde_json::value::RawValue;

use crate::types::StopReason;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GooglePart {
    Text {
        text: String,
        thinking: bool,
        thought_signature: Option<String>,
    },
    ToolCall {
        id: Option<String>,
        name: String,
        arguments: String,
        thought_signature: Option<String>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GoogleEvent {
    pub parts: Vec<GooglePart>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub finish_reason: Option<String>,
}

impl GoogleEvent {
    pub fn stop_reason(&self) -> StopReason {
        match self.finish_reason.as_deref() {
            None | Some("STOP") => StopReason::Stop,
            Some("MAX_TOKENS") => StopReason::Length,
            Some(_) => StopReason::Error,
        }
    }
}

type Object = HashMap<String, Box<RawValue>>;

fn member<T: serde::de::DeserializeOwned>(object: &Object, key: &str) -> Option<T> {
    serde_json::from_str(object.get(key)?.get()).ok()
}

fn compact(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let (mut quoted, mut escaped) = (false, false);
    for c in raw.chars() {
        if quoted {
            quoted = escaped || c != '"';
            escaped = !escaped && c == '\\';
        } else if c.is_ascii_whitespace() {
            continue;
        } else {
            quoted = c == '"';
        }
        out.push(c);
    }
    out
}

fn part(part: &Object) -> Option<GooglePart> {
    let thought_signature = member(part, "thoughtSignature");
    if part.contains_key("text") {
        let text: String = member(part, "text").filter(|t: &String| !t.is_empty())?;
        return Some(GooglePart::Text {
            text,
            thinking: member(part, "thought").unwrap_or(false),
            thought_signature,
        });
    }
    let call: Object = member(part, "functionCall")?;
    Some(GooglePart::ToolCall {
        id: member(&call, "id"),
        name: member(&call, "name").unwrap_or_default(),
        arguments: call
            .get("args")
            .map_or_else(String::new, |a| compact(a.get())),
        thought_signature,
    })
}

pub fn parse_google_event(data: &str) -> Option<GoogleEvent> {
    let top: Object = serde_json::from_str(data).ok()?;
    let candidate: Option<Object> = member::<Vec<Box<RawValue>>>(&top, "candidates")
        .and_then(|all| serde_json::from_str(all.first()?.get()).ok());
    let parts = candidate
        .as_ref()
        .and_then(|c| member::<Object>(c, "content"))
        .and_then(|content| member::<Vec<Box<RawValue>>>(&content, "parts"))
        .unwrap_or_default()
        .iter()
        .filter_map(|raw| part(&serde_json::from_str(raw.get()).ok()?))
        .collect();
    let usage: Object = member(&top, "usageMetadata").unwrap_or_default();
    let count = |key| member::<u64>(&usage, key).unwrap_or(0);
    Some(GoogleEvent {
        parts,
        input_tokens: count("promptTokenCount"),
        output_tokens: count("candidatesTokenCount") + count("thoughtsTokenCount"),
        total_tokens: count("totalTokenCount"),
        finish_reason: candidate.and_then(|c| member(&c, "finishReason")),
    })
}
