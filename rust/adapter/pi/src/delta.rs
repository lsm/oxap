use oxap_protocol::{ContentPart, ContentPartType, MessageContent};
use serde::Deserialize;
use serde_json::{value::RawValue, Value};

use crate::content::validate_tool_call_shape;
use crate::native::{decode_strict, Members};

#[derive(Default)]
pub(crate) struct Deltas {
    text: String,
    reasoning: String,
}

impl Deltas {
    pub(crate) fn record(&mut self, part: &ContentPart) {
        self.text.push_str(&part.text);
        self.reasoning.push_str(&part.reasoning);
    }

    pub(crate) fn fallback(&self) -> MessageContent {
        if self.reasoning.is_empty() {
            return MessageContent::from_text(&self.text);
        }
        let mut parts = vec![reasoning_part(&self.reasoning)];
        if !self.text.is_empty() {
            parts.push(text_part(&self.text));
        }
        MessageContent::from_parts(&parts)
    }
}

pub(crate) fn text_part(value: &str) -> ContentPart {
    ContentPart {
        part_type: ContentPartType::TEXT,
        text: value.into(),
        ..ContentPart::default()
    }
}

pub(crate) fn reasoning_part(value: &str) -> ContentPart {
    ContentPart {
        part_type: ContentPartType::REASONING,
        reasoning: value.into(),
        ..ContentPart::default()
    }
}

#[derive(Deserialize)]
struct Update {
    #[serde(rename = "assistantMessageEvent")]
    assistant_event: Box<RawValue>,
}

pub(crate) fn decode(raw: &str) -> Result<Option<ContentPart>, String> {
    let update: Update = decode_strict(raw)?;
    let Members(members) = decode_strict(update.assistant_event.get())?;
    let kind: String = decode_strict(
        members
            .iter()
            .find(|(name, _)| name == "type")
            .ok_or("assistant update requires type")?
            .1
            .get(),
    )?;
    let (indexed, texts, carried): (bool, &[&str], &[&str]) = match kind.as_str() {
        "start" => (false, &[], &[]),
        "text_start" | "thinking_start" => (true, &[], &[]),
        "text_delta" | "thinking_delta" | "toolcall_delta" => (true, &["delta"], &[]),
        "text_end" | "thinking_end" => (true, &["content"], &[]),
        "toolcall_start" => (true, &["id", "toolName"], &[]),
        "toolcall_end" => (true, &[], &["toolCall"]),
        "done" => (false, &["reason"], &["message"]),
        "error" => (false, &["reason"], &["error"]),
        _ => return Err("unknown assistant update type".into()),
    };
    let required = texts
        .iter()
        .chain(carried)
        .chain(indexed.then_some(&"contentIndex"));
    for name in required {
        if !members.iter().any(|(field, _)| field == name) {
            return Err(format!("assistant update requires {name}"));
        }
    }
    let mut delta = None;
    for (name, raw) in members {
        let value: Value = serde_json::from_str(raw.get()).map_err(|error| error.to_string())?;
        if texts.iter().any(|field| name.eq_ignore_ascii_case(field)) {
            if !value.is_string() && !value.is_null() {
                return Err(format!("invalid assistant update member {name}"));
            }
            if name.eq_ignore_ascii_case("delta") {
                delta = Some(value);
            }
        } else if indexed && name.eq_ignore_ascii_case("contentIndex") {
            if name == "contentIndex" && !value.is_null() && !value.as_i64().is_some_and(|n| n >= 0)
            {
                return Err("invalid assistant update contentIndex".into());
            }
        } else if carried.iter().any(|field| name.eq_ignore_ascii_case(field)) {
            if name == "toolCall" {
                validate_tool_call_shape(&value)?;
            }
        } else if !name.eq_ignore_ascii_case("type") {
            return Err(format!("unknown assistant update member {name}"));
        }
    }
    let text = delta.as_ref().and_then(Value::as_str).unwrap_or_default();
    Ok(match kind.as_str() {
        "text_delta" => Some(text_part(text)),
        "thinking_delta" => Some(reasoning_part(text)),
        _ => None,
    })
}
