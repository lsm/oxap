use crate::envelope::{scoped, Envelope, Ids, CODE_PROTOCOL_VIOLATION, PROFILE, PROTOCOL, VERSION};
use crate::usage::Usage;
use oxap_provider::AssistantBlock;
use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Started,
    Delta,
    Ended,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalBlock {
    Text(String),
    Reasoning {
        reasoning: String,
        carry: String,
    },
    ToolCall {
        tool_call_id: String,
        name: String,
        arguments_json: String,
        carry: String,
    },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WireBlock<'a> {
    Text {
        text: &'a str,
    },
    Reasoning {
        reasoning: &'a str,
        #[serde(skip_serializing_if = "str::is_empty")]
        carry: &'a str,
    },
    ToolCall {
        tool_call_id: &'a str,
        name: &'a str,
        arguments_json: &'a RawValue,
        #[serde(skip_serializing_if = "str::is_empty")]
        carry: &'a str,
    },
}

#[derive(Serialize)]
#[serde(untagged)]
enum WireContent<'a> {
    Empty(&'a str),
    Blocks(Vec<WireBlock<'a>>),
}

#[derive(Serialize)]
struct WireMessage<'a> {
    role: &'a str,
    content: WireContent<'a>,
}

#[derive(Serialize)]
struct WireCompleted<'a> {
    stop_reason: &'a str,
    message: WireMessage<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    usage: Option<&'a Usage>,
}

impl TerminalBlock {
    fn wire(&self) -> Option<WireBlock<'_>> {
        Some(match self {
            TerminalBlock::Text(text) => WireBlock::Text { text },
            TerminalBlock::Reasoning { reasoning, carry } => {
                WireBlock::Reasoning { reasoning, carry }
            }
            TerminalBlock::ToolCall {
                tool_call_id,
                name,
                arguments_json,
                carry,
            } => WireBlock::ToolCall {
                tool_call_id,
                name,
                arguments_json: serde_json::from_str(arguments_json).ok()?,
                carry,
            },
        })
    }
}

pub fn parts_of(blocks: &[AssistantBlock]) -> Vec<TerminalBlock> {
    blocks
        .iter()
        .map(|block| match block {
            AssistantBlock::Text(part) => TerminalBlock::Text(part.text.clone()),
            AssistantBlock::Thinking(part) => TerminalBlock::Reasoning {
                reasoning: part.thinking.clone(),
                carry: part.signature.clone(),
            },
            AssistantBlock::ToolCall(call) => TerminalBlock::ToolCall {
                tool_call_id: call.id.clone(),
                name: call.name.clone(),
                arguments_json: if call.arguments.is_empty() {
                    "{}".into()
                } else {
                    call.arguments.clone()
                },
                carry: call.thought_signature.clone().unwrap_or_default(),
            },
        })
        .collect()
}

fn raw(payload: &impl Serialize) -> Box<RawValue> {
    serde_json::value::to_raw_value(payload).unwrap_or_default()
}

pub struct State {
    ids: Arc<Ids>,
    inference_id: String,
    model_ref: String,
    sequence: u64,
    refused: bool,
    pub(crate) open: Option<(usize, &'static str)>,
    pub(crate) ended: Vec<TerminalBlock>,
    pub(crate) terminal: bool,
    pub(crate) open_text: String,
    pub(crate) open_call: Option<(String, String)>,
}

impl State {
    pub fn new(ids: Arc<Ids>, inference_id: &str, model_ref: &str) -> Self {
        State {
            ids,
            inference_id: inference_id.into(),
            model_ref: model_ref.into(),
            sequence: 0,
            refused: false,
            open: None,
            ended: Vec::new(),
            terminal: false,
            open_text: String::new(),
            open_call: None,
        }
    }

    pub fn inference_id(&self) -> &str {
        &self.inference_id
    }

    pub fn terminal(&self) -> bool {
        self.terminal
    }

    pub fn snapshot(&self) -> Option<Value> {
        if self.terminal {
            return None;
        }
        let mut content: Vec<Value> = self
            .ended
            .iter()
            .filter_map(TerminalBlock::wire)
            .map(|block| json!(block))
            .collect();
        let text = &self.open_text;
        content.extend(match (self.open, &self.open_call) {
            (Some((_, "tool_call")), Some((id, name))) => Some(
                json!({"type": "tool_call", "tool_call_id": id, "name": name, "arguments_partial": text}),
            ),
            (Some((_, "reasoning")), _) => Some(json!({"type": "reasoning", "reasoning": text})),
            (Some(_), _) => Some(json!({"type": "text", "text": text})),
            (None, _) => None,
        });
        let content = if content.is_empty() {
            json!("")
        } else {
            json!(content)
        };
        Some(json!([{"role": "assistant", "content": content}]))
    }

    pub fn part(&mut self, part: Part, payload: &impl Serialize) -> Result<Envelope, Refused> {
        let kind = match part {
            Part::Started => "inference.part.started",
            Part::Delta => "inference.part.delta",
            Part::Ended => "inference.part.ended",
        };
        self.emit(kind, None, raw(payload), true)
    }

    fn emit(
        &mut self,
        kind: &str,
        in_reply_to: Option<&str>,
        payload: Box<RawValue>,
        allocated: bool,
    ) -> Result<Envelope, Refused> {
        if self.refused && allocated {
            return Err(Refused);
        }
        let sequence = scoped(kind).then(|| {
            self.sequence += 1;
            self.sequence
        });
        Ok(Envelope {
            protocol: PROTOCOL,
            version: VERSION,
            profile: PROFILE,
            kind: kind.into(),
            id: self.ids.next(),
            in_reply_to: in_reply_to.map(Into::into),
            inference_id: allocated.then(|| self.inference_id.clone()),
            sequence,
            payload,
        })
    }

    pub fn started(&mut self, now_millis: i64) -> Result<Envelope, Refused> {
        let payload = json!({"model_ref": self.model_ref, "started_at_ms": now_millis});
        self.emit("inference.started", None, raw(&payload), true)
    }

    pub fn accepted(
        &mut self,
        request_id: &str,
        include_snapshot: &str,
    ) -> Result<Envelope, Refused> {
        let payload = json!({"accepted": true, "honoured": {"include_snapshot": include_snapshot}});
        self.emit(
            "inference.create.response",
            Some(request_id),
            raw(&payload),
            true,
        )
    }

    pub fn refused(
        &mut self,
        request_id: &str,
        code: &str,
        message: &str,
    ) -> Result<Envelope, Refused> {
        let payload = json!({"accepted": false, "error": {"code": code, "message": message}});
        let envelope = self.emit(
            "inference.create.response",
            Some(request_id),
            raw(&payload),
            false,
        )?;
        self.refused = true;
        Ok(envelope)
    }

    pub fn completed(
        &mut self,
        stop_reason: &str,
        content: &[TerminalBlock],
    ) -> Result<Envelope, Refused> {
        self.completed_with_usage(stop_reason, content, None)
    }

    pub fn completed_with_usage(
        &mut self,
        stop_reason: &str,
        content: &[TerminalBlock],
        usage: Option<&Usage>,
    ) -> Result<Envelope, Refused> {
        let Some(blocks) = content
            .iter()
            .map(TerminalBlock::wire)
            .collect::<Option<Vec<_>>>()
        else {
            return self.failed_with_usage(
                CODE_PROTOCOL_VIOLATION,
                "the provider streamed a tool call whose arguments_json is not json",
                usage,
            );
        };
        let content = if blocks.is_empty() {
            WireContent::Empty("")
        } else {
            WireContent::Blocks(blocks)
        };
        let payload = WireCompleted {
            stop_reason,
            message: WireMessage {
                role: "assistant",
                content,
            },
            usage,
        };
        self.settle("inference.completed", raw(&payload))
    }

    pub fn failed(&mut self, code: &str, message: &str) -> Result<Envelope, Refused> {
        self.failed_with_usage(code, message, None)
    }

    pub fn failed_with_usage(
        &mut self,
        code: &str,
        message: &str,
        usage: Option<&Usage>,
    ) -> Result<Envelope, Refused> {
        let mut payload = json!({"error": {"code": code, "message": message}});
        if let Some(usage) = usage {
            payload["usage"] = json!(usage);
        }
        self.settle("inference.failed", raw(&payload))
    }

    fn settle(&mut self, kind: &str, payload: Box<RawValue>) -> Result<Envelope, Refused> {
        let envelope = self.emit(kind, None, payload, true)?;
        self.terminal = true;
        self.open = None;
        Ok(envelope)
    }
}
