use std::collections::BTreeMap;

use oxap_adapter::gojson::zero;
use oxap_protocol::{ContentPart, ContentPartType, MessageContent};
use serde::{de::IgnoredAny, Deserialize};

use crate::native::{
    decode_data, Error, Event, TYPE_REASONING_DELTA, TYPE_REASONING_ENDED, TYPE_TEXT_DELTA,
    TYPE_TEXT_ENDED,
};

type PartKey = (bool, i64, String);

#[derive(Default)]
pub(crate) struct Parts {
    seen: BTreeMap<PartKey, Option<String>>,
    completed: Vec<ContentPart>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delta {
    #[serde(rename = "sessionID")]
    _session_id: String,
    #[serde(default, rename = "assistantMessageID", deserialize_with = "zero")]
    message_id: String,
    #[serde(default, deserialize_with = "zero")]
    ordinal: i64,
    #[serde(default, deserialize_with = "zero")]
    delta: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ended {
    #[serde(rename = "sessionID")]
    _session_id: String,
    #[serde(default, rename = "assistantMessageID", deserialize_with = "zero")]
    message_id: String,
    #[serde(default, deserialize_with = "zero")]
    ordinal: i64,
    #[serde(default, deserialize_with = "zero")]
    text: String,
    #[serde(default, rename = "state")]
    _state: Option<IgnoredAny>,
    #[serde(default, rename = "native")]
    _native: Option<IgnoredAny>,
}

impl Parts {
    pub(crate) fn observe(&mut self, event: &Event) -> Result<Option<ContentPart>, Error> {
        match event.kind.as_str() {
            TYPE_TEXT_DELTA | TYPE_REASONING_DELTA => {
                let data: Delta = decode_data(event)?;
                let reasoning = event.kind == TYPE_REASONING_DELTA;
                if data.delta.is_empty() {
                    return Ok(None);
                }
                let streamed = self
                    .seen
                    .entry((reasoning, data.ordinal, data.message_id))
                    .or_insert_with(|| Some(String::new()));
                Ok(streamed.as_mut().map(|streamed| {
                    streamed.push_str(&data.delta);
                    part(reasoning, data.delta)
                }))
            }
            TYPE_TEXT_ENDED | TYPE_REASONING_ENDED => {
                let data: Ended = decode_data(event)?;
                let reasoning = event.kind == TYPE_REASONING_ENDED;
                let key = (reasoning, data.ordinal, data.message_id);
                let suffix = match self.seen.insert(key, None) {
                    Some(None) => return Ok(None),
                    Some(Some(prefix)) => data.text.strip_prefix(&prefix).unwrap_or(""),
                    None => &data.text,
                };
                let delta = (!suffix.is_empty()).then(|| part(reasoning, suffix.to_owned()));
                self.completed.push(part(reasoning, data.text));
                Ok(delta)
            }
            _ => Ok(None),
        }
    }

    pub(crate) fn content(&self) -> MessageContent {
        if self.completed.is_empty() {
            MessageContent::from_text("")
        } else {
            MessageContent::from_parts(&self.completed)
        }
    }
}

fn part(reasoning: bool, value: String) -> ContentPart {
    if reasoning {
        ContentPart {
            part_type: ContentPartType::REASONING,
            reasoning: value,
            ..ContentPart::default()
        }
    } else {
        ContentPart {
            part_type: ContentPartType::TEXT,
            text: value,
            ..ContentPart::default()
        }
    }
}
