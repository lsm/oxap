use oxap_adapter::{runtime::Runtime, Error};
use oxap_protocol::{
    ContentDeltaPayload, Envelope, EnvelopeType, Message, MessageContent, MessageId, MessageRole,
    ProtocolError, RunCancelledPayload, RunCompletedPayload, RunFailedPayload, RunId,
    RunStartedPayload, RunStatus, SessionId,
};
use serde::Serialize;
use serde_json::{value::RawValue, Value};

use crate::adapter::capability_revision;
use crate::delta::{self, reasoning_part, text_part, Deltas};
use crate::lifecycle::{LifecycleNotice, RunLifecycle};
use crate::native::{decode_strict, Event, EVENT_MESSAGE_UPDATE};
use crate::settlement::{FinalMessage, RunSettlement, Settlement};

pub struct RunEvents {
    lifecycle: RunLifecycle,
    settlement: RunSettlement,
    deltas: Deltas,
    revision: String,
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
            deltas: Deltas::default(),
            revision: capability_revision(),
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
        if self.terminal {
            return Ok(events);
        }
        for notice in self.lifecycle.observe(event) {
            let envelope = match notice {
                LifecycleNotice::Started => {
                    let now = self.runtime.now_ms();
                    let started = RunStartedPayload {
                        session_id: self.session_id.clone(),
                        run_id: self.run_id.clone(),
                        status: RunStatus::RUNNING,
                        started_at_ms: now,
                        ..RunStartedPayload::default()
                    };
                    Some(self.emit(EnvelopeType::RUN_STARTED, &started, now)?)
                }
                LifecycleNotice::Event(event) if event.kind == EVENT_MESSAGE_UPDATE => {
                    self.message_update(&event.raw)?
                }
                notice => self
                    .settlement
                    .observe(notice, false)
                    .map(|settlement| self.settle(settlement))
                    .transpose()?,
            };
            events.extend(envelope);
            if self.terminal {
                break;
            }
        }
        Ok(events)
    }

    fn message_update(&mut self, raw: &str) -> Result<Option<Envelope>, Error> {
        let part = match delta::decode(raw) {
            Ok(Some(part)) => part,
            Ok(None) => return Ok(None),
            Err(message) => {
                return self
                    .settle(Settlement::Failed {
                        code: "pi_invalid_message_update",
                        message,
                    })
                    .map(Some)
            }
        };
        self.deltas.record(&part);
        let payload = ContentDeltaPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            message_id: Some(self.message_id.clone()),
            part,
        };
        self.emit(EnvelopeType::CONTENT_DELTA, &payload, self.runtime.now_ms())
            .map(Some)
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
                content: final_content(&message.content, &self.deltas)?,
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
        event.capability_revision = Some(self.revision.clone());
        Ok(event)
    }
}

fn final_content(content: &RawValue, deltas: &Deltas) -> Result<MessageContent, String> {
    let blocks = match decode_strict(content.get())? {
        Value::String(text) => return Ok(MessageContent::from_text(&text)),
        Value::Null => return Ok(MessageContent::from_text("")),
        Value::Array(blocks) if blocks.is_empty() => return Ok(deltas.fallback()),
        Value::Array(blocks) => blocks,
        _ => return Err("invalid final content".into()),
    };
    let parts = blocks
        .into_iter()
        .map(|block| match block["type"].as_str() {
            Some("text") => Ok(text_part(block["text"].as_str().unwrap_or_default())),
            Some("thinking") => Ok(reasoning_part(
                block["thinking"].as_str().unwrap_or_default(),
            )),
            _ => Err("final content requires an emitted tool call".into()),
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(MessageContent::from_parts(&parts))
}
