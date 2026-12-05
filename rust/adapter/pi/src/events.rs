use oxap_adapter::{runtime::Runtime, Error};
use oxap_protocol::{
    ContentPart, ContentPartType, Envelope, EnvelopeType, Message, MessageContent, MessageId,
    MessageRole, ProtocolError, RunCancelledPayload, RunCompletedPayload, RunFailedPayload, RunId,
    RunStartedPayload, RunStatus, SessionId,
};
use serde::Serialize;
use serde_json::{value::RawValue, Value};

use crate::lifecycle::{LifecycleNotice, RunLifecycle};
use crate::native::{decode_strict, Event};
use crate::settlement::{FinalMessage, RunSettlement, Settlement};

pub struct RunEvents {
    lifecycle: RunLifecycle,
    settlement: RunSettlement,
    session_id: SessionId,
    run_id: RunId,
    message_id: MessageId,
    runtime: Runtime,
    sequence: u64,
    terminal: bool,
}

impl RunEvents {
    pub fn new(session_id: SessionId, run_id: RunId, runtime: Runtime) -> Self {
        Self {
            lifecycle: RunLifecycle::default(),
            settlement: RunSettlement::default(),
            session_id,
            run_id,
            message_id: runtime.new_id("message").into(),
            runtime,
            sequence: 0,
            terminal: false,
        }
    }

    pub fn observe(&mut self, event: Event) -> Result<Vec<Envelope>, Error> {
        let mut events = Vec::new();
        if !self.terminal {
            for notice in self.lifecycle.observe(event) {
                if matches!(notice, LifecycleNotice::Started) {
                    let now = self.runtime.now_ms();
                    let started = RunStartedPayload {
                        session_id: self.session_id.clone(),
                        run_id: self.run_id.clone(),
                        status: RunStatus::RUNNING,
                        started_at_ms: now,
                        ..RunStartedPayload::default()
                    };
                    events.push(self.emit(EnvelopeType::RUN_STARTED, &started, now)?);
                } else if let Some(settlement) = self.settlement.observe(notice, false) {
                    events.push(self.settle(settlement)?);
                    break;
                }
            }
        }
        Ok(events)
    }

    pub(crate) fn process_exit(&mut self, message: String) -> Result<Option<Envelope>, Error> {
        if self.terminal {
            return Ok(None);
        }
        self.settle(Settlement::Failed {
            code: "pi_process_exit",
            message,
        })
        .map(Some)
    }

    fn settle(&mut self, settlement: Settlement) -> Result<Envelope, Error> {
        let now = self.runtime.now_ms();
        let session_id = self.session_id.clone();
        let run_id = self.run_id.clone();
        self.terminal = true;
        match settlement {
            Settlement::Completed(message) => match self.completed(message) {
                Ok(payload) => self.emit(EnvelopeType::RUN_COMPLETED, &payload, now),
                Err(error) => self.fail("pi_invalid_final_message", error, now),
            },
            Settlement::Failed { code, message } => self.fail(code, message, now),
            Settlement::Cancelled => self.emit(
                EnvelopeType::RUN_CANCELLED,
                &RunCancelledPayload {
                    session_id,
                    run_id,
                    reason: "Pi settled after abort intent".into(),
                    ..RunCancelledPayload::default()
                },
                now,
            ),
        }
    }

    fn completed(&self, message: FinalMessage) -> Result<RunCompletedPayload, String> {
        Ok(RunCompletedPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            final_response: Message {
                id: Some(self.message_id.clone()),
                role: MessageRole::ASSISTANT,
                content: final_content(&message.content)?,
                ..Message::default()
            },
            stop_reason: message.stop_reason,
            ..RunCompletedPayload::default()
        })
    }

    fn fail(&mut self, code: &str, message: String, now: i64) -> Result<Envelope, Error> {
        self.emit(
            EnvelopeType::RUN_FAILED,
            &RunFailedPayload {
                session_id: self.session_id.clone(),
                run_id: self.run_id.clone(),
                error: ProtocolError {
                    code: code.into(),
                    message,
                    ..ProtocolError::default()
                },
                ..RunFailedPayload::default()
            },
            now,
        )
    }

    fn emit(
        &mut self,
        kind: EnvelopeType,
        payload: &impl Serialize,
        now: i64,
    ) -> Result<Envelope, Error> {
        let mut event =
            Envelope::new(kind, self.runtime.new_id("event"), payload).map_err(Error::harness)?;
        self.sequence += 1;
        event.sequence = Some(self.sequence);
        event.timestamp_ms = Some(now);
        event.session_id = Some(self.session_id.clone());
        event.run_id = Some(self.run_id.clone());
        Ok(event)
    }
}

fn final_content(content: &RawValue) -> Result<MessageContent, String> {
    let blocks = match decode_strict(content.get())? {
        Value::String(text) => return Ok(MessageContent::from_text(&text)),
        Value::Null => return Ok(MessageContent::from_text("")),
        Value::Array(blocks) if blocks.is_empty() => return Ok(MessageContent::from_text("")),
        Value::Array(blocks) => blocks,
        _ => return Err("invalid final content".into()),
    };
    let parts = blocks
        .into_iter()
        .map(|block| match block["type"].as_str() {
            Some("text") => Ok(ContentPart {
                part_type: ContentPartType::TEXT,
                text: block["text"].as_str().unwrap_or_default().into(),
                ..ContentPart::default()
            }),
            Some("thinking") => Ok(ContentPart {
                part_type: ContentPartType::REASONING,
                reasoning: block["thinking"].as_str().unwrap_or_default().into(),
                ..ContentPart::default()
            }),
            _ => Err("final content requires an emitted tool call".into()),
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(MessageContent::from_parts(&parts))
}
