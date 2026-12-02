use crate::envelope::{Envelope, CODE_PROTOCOL_VIOLATION, CODE_PROVIDER_UNAVAILABLE};
use crate::state::{parts_of, Part, Refused, State, TerminalBlock};
use crate::usage::{failure_code, Usage};
use oxap_provider::{AssistantBlock, AssistantMessage, Event, StopReason, ToolCall};
use serde::Serialize;
use serde_json::json;
use serde_json::value::RawValue;

#[derive(Serialize)]
struct CallPayload<'a> {
    tool_call_id: &'a str,
    name: &'a str,
    arguments_json: &'a RawValue,
}

#[derive(Serialize)]
struct EndedCall<'a> {
    part_index: usize,
    part_kind: &'a str,
    tool_call: CallPayload<'a>,
    #[serde(skip_serializing_if = "str::is_empty")]
    carry: &'a str,
}

pub const CODE_ENDPOINT_ERROR: &str = "endpoint_error";
pub const CODE_ABORTED: &str = "aborted";
pub const REASON_CANCELLED: &str = "request cancelled";

const UNASSEMBLED: &str = "the endpoint could not assemble a terminal for this inference";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PumpError {
    Refused,
    TerminalEmitted,
    PartAlreadyOpen,
    NoOpenPart,
    PartIndexMismatch,
    ToolCallIdentityNeeded,
    ToolCallNeedsCall,
    PartKindMismatch,
}

impl From<Refused> for PumpError {
    fn from(_: Refused) -> Self {
        PumpError::Refused
    }
}

impl State {
    pub fn pump(&mut self, event: &Event, now_millis: i64) -> Result<Vec<Envelope>, PumpError> {
        if self.terminal && !matches!(event, Event::Keepalive) {
            return Err(PumpError::TerminalEmitted);
        }
        let envelope = match event {
            Event::Keepalive => return Ok(Vec::new()),
            Event::Start { .. } => self.started(now_millis)?,
            Event::TextStart { content_index, .. } => {
                self.part_started(*content_index, "text", None)?
            }
            Event::ThinkingStart { content_index, .. } => {
                self.part_started(*content_index, "reasoning", None)?
            }
            Event::ToolCallStart {
                content_index,
                id,
                name,
                ..
            } => self.part_started(*content_index, "tool_call", Some((id, name)))?,
            Event::TextDelta {
                content_index,
                delta,
                ..
            }
            | Event::ThinkingDelta {
                content_index,
                delta,
                ..
            }
            | Event::ToolCallDelta {
                content_index,
                delta,
                ..
            } => {
                self.check_open(*content_index)?;
                self.open_text.push_str(delta);
                self.part(
                    Part::Delta,
                    &json!({"part_index": content_index, "delta": delta}),
                )?
            }
            Event::TextEnd {
                content_index,
                text,
                ..
            } => self.part_ended_text(*content_index, "text", text, String::new())?,
            Event::ThinkingEnd {
                content_index,
                thinking,
                partial,
            } => {
                let carry = match partial.content.get(*content_index) {
                    Some(AssistantBlock::Thinking(part)) => part.signature.clone(),
                    _ => String::new(),
                };
                self.part_ended_text(*content_index, "reasoning", thinking, carry)?
            }
            Event::ToolCallEnd {
                content_index,
                tool_call,
                ..
            } => self.part_ended_tool_call(*content_index, tool_call)?,
            Event::Done { message } => self.settle_done(message)?,
            Event::Error { reason } => {
                self.open = None;
                if reason == REASON_CANCELLED {
                    self.failed(CODE_ABORTED, "the caller cancelled this inference")?
                } else if reason.is_empty() {
                    self.failed(CODE_PROVIDER_UNAVAILABLE, "the provider stream failed")?
                } else {
                    self.failed(failure_code(reason), reason)?
                }
            }
        };
        Ok(vec![envelope])
    }

    fn part_started(
        &mut self,
        index: usize,
        kind: &'static str,
        identity: Option<(&String, &String)>,
    ) -> Result<Envelope, PumpError> {
        if self.open.is_some() {
            return Err(PumpError::PartAlreadyOpen);
        }
        let mut payload = json!({"part_index": index, "part_kind": kind});
        if let Some((id, name)) = identity {
            if id.is_empty() || name.is_empty() {
                return Err(PumpError::ToolCallIdentityNeeded);
            }
            payload["tool_call_id"] = json!(id);
            payload["name"] = json!(name);
        }
        self.open = Some((index, kind));
        self.open_text.clear();
        self.open_call = identity.map(|(id, name)| (id.clone(), name.clone()));
        Ok(self.part(Part::Started, &payload)?)
    }

    fn check_open(&self, index: usize) -> Result<&'static str, PumpError> {
        match self.open {
            None => Err(PumpError::NoOpenPart),
            Some((open, _)) if open != index => Err(PumpError::PartIndexMismatch),
            Some((_, kind)) => Ok(kind),
        }
    }

    fn part_ended_text(
        &mut self,
        index: usize,
        kind: &'static str,
        text: &str,
        carry: String,
    ) -> Result<Envelope, PumpError> {
        match self.check_open(index)? {
            "tool_call" => return Err(PumpError::ToolCallNeedsCall),
            open if open != kind => return Err(PumpError::PartKindMismatch),
            _ => {}
        }
        self.open = None;
        let mut payload = json!({"part_index": index, "part_kind": kind, "text": text});
        if !carry.is_empty() {
            payload["carry"] = json!(carry);
        }
        let envelope = self.part(Part::Ended, &payload)?;
        self.ended.push(if kind == "reasoning" {
            TerminalBlock::Reasoning {
                reasoning: text.into(),
                carry,
            }
        } else {
            TerminalBlock::Text(text.into())
        });
        Ok(envelope)
    }

    fn part_ended_tool_call(
        &mut self,
        index: usize,
        call: &ToolCall,
    ) -> Result<Envelope, PumpError> {
        if self.check_open(index)? != "tool_call" {
            return Err(PumpError::PartKindMismatch);
        }
        if call.id.is_empty() || call.name.is_empty() {
            return Err(PumpError::ToolCallNeedsCall);
        }
        let block = parts_of(&[AssistantBlock::ToolCall(call.clone())]).remove(0);
        let TerminalBlock::ToolCall {
            arguments_json,
            carry,
            ..
        } = &block
        else {
            return Err(PumpError::ToolCallNeedsCall);
        };
        let Ok(arguments_json) = serde_json::from_str::<&RawValue>(arguments_json) else {
            return Ok(self.failed(
                CODE_PROTOCOL_VIOLATION,
                "the provider streamed a tool call whose arguments_json is not json",
            )?);
        };
        let payload = EndedCall {
            part_index: index,
            part_kind: "tool_call",
            tool_call: CallPayload {
                tool_call_id: &call.id,
                name: &call.name,
                arguments_json,
            },
            carry,
        };
        self.open = None;
        let envelope = self.part(Part::Ended, &payload)?;
        self.ended.push(block);
        Ok(envelope)
    }

    fn settle_done(&mut self, message: &AssistantMessage) -> Result<Envelope, PumpError> {
        if self.open.take().is_some() {
            return Ok(self.failed(CODE_ENDPOINT_ERROR, UNASSEMBLED)?);
        }
        let usage = Usage::from(&message.usage);
        if message.stop_reason == StopReason::Error {
            let reported = "the provider reported a failure";
            return Ok(self.failed_with_usage(
                CODE_PROVIDER_UNAVAILABLE,
                reported,
                Some(&usage),
            )?);
        }
        let content = parts_of(&message.content);
        let empty_text = content
            .iter()
            .all(|block| matches!(block, TerminalBlock::Text(text) if text.is_empty()));
        if content != self.ended && !(self.ended.is_empty() && empty_text) {
            return Ok(self.failed_with_usage(CODE_ENDPOINT_ERROR, UNASSEMBLED, Some(&usage))?);
        }
        let stop = message.stop_reason.as_str();
        Ok(self.completed_with_usage(stop, &content, Some(&usage))?)
    }
}
