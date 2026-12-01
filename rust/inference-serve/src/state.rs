use crate::envelope::{scoped, Envelope, Ids, CODE_PROTOCOL_VIOLATION};
use oxap_provider::AssistantBlock;
use serde_json::{json, Map, Value};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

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

impl TerminalBlock {
    fn to_value(&self) -> Result<Value, String> {
        let mut out = Map::new();
        let carry = match self {
            TerminalBlock::Text(text) => {
                out.insert("type".into(), json!("text"));
                out.insert("text".into(), json!(text));
                ""
            }
            TerminalBlock::Reasoning { reasoning, carry } => {
                out.insert("type".into(), json!("reasoning"));
                out.insert("reasoning".into(), json!(reasoning));
                carry
            }
            TerminalBlock::ToolCall {
                tool_call_id,
                name,
                arguments_json,
                carry,
            } => {
                let arguments: Value = serde_json::from_str(arguments_json).map_err(|_| {
                    "the provider streamed a tool call whose arguments_json is not json".to_string()
                })?;
                out.insert("type".into(), json!("tool_call"));
                out.insert("tool_call_id".into(), json!(tool_call_id));
                out.insert("name".into(), json!(name));
                out.insert("arguments_json".into(), arguments);
                carry
            }
        };
        if !carry.is_empty() {
            out.insert("carry".into(), json!(carry));
        }
        Ok(Value::Object(out))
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

pub struct State {
    ids: Arc<Ids>,
    inference_id: String,
    model_ref: String,
    sequence: u64,
    refused: bool,
}

impl State {
    pub fn new(ids: Arc<Ids>, inference_id: &str, model_ref: &str) -> Self {
        State {
            ids,
            inference_id: inference_id.into(),
            model_ref: model_ref.into(),
            sequence: 0,
            refused: false,
        }
    }

    pub fn emit(
        &mut self,
        kind: &str,
        in_reply_to: Option<&str>,
        payload: Value,
    ) -> Result<Envelope, Refused> {
        self.emit_allocated(kind, in_reply_to, payload, scoped(kind))
    }

    fn emit_allocated(
        &mut self,
        kind: &str,
        in_reply_to: Option<&str>,
        payload: Value,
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
        self.emit("inference.started", None, payload)
    }

    pub fn accepted(
        &mut self,
        request_id: &str,
        include_snapshot: &str,
    ) -> Result<Envelope, Refused> {
        let payload = json!({"accepted": true, "honoured": {"include_snapshot": include_snapshot}});
        self.emit_allocated("inference.create.response", Some(request_id), payload, true)
    }

    pub fn refused(
        &mut self,
        request_id: &str,
        code: &str,
        message: &str,
    ) -> Result<Envelope, Refused> {
        let payload = json!({"accepted": false, "error": {"code": code, "message": message}});
        let envelope = self.emit_allocated(
            "inference.create.response",
            Some(request_id),
            payload,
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
        let blocks: Result<Vec<Value>, String> =
            content.iter().map(TerminalBlock::to_value).collect();
        let blocks = match blocks {
            Ok(blocks) => blocks,
            Err(message) => return self.failed(CODE_PROTOCOL_VIOLATION, &message),
        };
        let content = if blocks.is_empty() {
            json!("")
        } else {
            Value::Array(blocks)
        };
        let payload = json!({
            "stop_reason": stop_reason,
            "message": {"role": "assistant", "content": content},
        });
        self.emit("inference.completed", None, payload)
    }

    pub fn failed(&mut self, code: &str, message: &str) -> Result<Envelope, Refused> {
        let payload = json!({"error": {"code": code, "message": message}});
        self.emit("inference.failed", None, payload)
    }
}
