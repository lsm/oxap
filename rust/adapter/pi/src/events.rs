use oxap_adapter::{runtime::Runtime, Error};
use oxap_protocol::{
    ActionCallPayload, ContentDeltaPayload, ContentPart, ContentPartType, Envelope, EnvelopeId,
    EnvelopeType, Message, MessageContent, MessageId, MessageRole, ProtocolError,
    RunCancelledPayload, RunCompletedPayload, RunFailedPayload, RunId, RunStartedPayload,
    RunStatus, SessionId, SubmissionId, ToolCallId,
};
use serde::Serialize;
use serde_json::{value::RawValue, Value};

use crate::adapter::{capability_revision, ENDPOINT_ID};
use crate::delta::{self, reasoning_part, text_part, Deltas};
use crate::lifecycle::{LifecycleNotice, RunLifecycle};
use crate::native::{decode_strict, Event, EVENT_MESSAGE_UPDATE};
use crate::settlement::{FinalMessage, OpenTools, RunSettlement, Settlement};
use crate::tools::{is_tool_event, Change, RunTools};

pub struct RunEvents {
    lifecycle: RunLifecycle,
    settlement: RunSettlement,
    deltas: Deltas,
    revision: String,
    session_id: SessionId,
    run_id: RunId,
    message_id: MessageId,
    model_id: String,
    submission_id: Option<SubmissionId>,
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
            model_id: String::new(),
            submission_id: None,
            runtime,
            sequence: 0,
            terminal: false,
        }
    }

    pub(crate) fn with_model(mut self, model_id: String) -> Self {
        self.model_id = model_id;
        self
    }

    pub(crate) fn take_submission_id(&mut self) -> Option<SubmissionId> {
        self.submission_id.take()
    }

    pub fn observe(&mut self, event: Event) -> Result<Vec<Envelope>, Error> {
        let mut events = Vec::new();
        if self.terminal {
            return Ok(events);
        }
        for notice in self.lifecycle.observe(event) {
            match notice {
                LifecycleNotice::Started => {
                    let now = self.runtime.now_ms();
                    let started = RunStartedPayload {
                        session_id: self.session_id.clone(),
                        run_id: self.run_id.clone(),
                        status: RunStatus::RUNNING,
                        model_id: self.model_id.clone(),
                        started_at_ms: now,
                        ..RunStartedPayload::default()
                    };
                    events.push(self.emit(EnvelopeType::RUN_STARTED, &started, now)?);
                    self.submission_id = Some(self.runtime.new_id("submission").into());
                }
                LifecycleNotice::Event(event) if event.kind == EVENT_MESSAGE_UPDATE => {
                    self.message_update(&event.raw, &mut events)?;
                }
                LifecycleNotice::Event(event) if is_tool_event(&event.kind) => {
                    self.tool_update(&event, &mut events)?;
                }
                notice => {
                    if let Some(settlement) = self.settlement.observe_candidate(notice, false) {
                        self.settle(settlement, &mut events)?;
                    }
                }
            }
            if self.terminal {
                break;
            }
        }
        Ok(events)
    }

    fn message_update(&mut self, raw: &str, events: &mut Vec<Envelope>) -> Result<(), Error> {
        let part = match delta::decode(raw) {
            Ok(Some(part)) => part,
            Ok(None) => return Ok(()),
            Err(message) => {
                return self.settle(
                    Settlement::Failed {
                        code: "pi_invalid_message_update",
                        message,
                        open_tools: OpenTools::Cancel,
                    },
                    events,
                )
            }
        };
        self.deltas.record(&part);
        let payload = ContentDeltaPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            message_id: Some(self.message_id.clone()),
            part,
        };
        events.push(self.emit(EnvelopeType::CONTENT_DELTA, &payload, self.runtime.now_ms())?);
        Ok(())
    }

    fn tool_update(&mut self, event: &Event, events: &mut Vec<Envelope>) -> Result<(), Error> {
        let (index, change) = match self.settlement.tools.observe(event) {
            Ok(update) => update,
            Err((code, message)) => {
                return self.settle(
                    Settlement::Failed {
                        code,
                        message,
                        open_tools: OpenTools::Cancel,
                    },
                    events,
                )
            }
        };
        let tool = &self.settlement.tools.0[index];
        let (id, reply) = match &tool.wire {
            Some((id, reply)) => (id.clone(), Some(reply.clone())),
            None => (self.runtime.new_id("tool-call").into(), None),
        };
        let mut payload = self.tool_payload(id.clone(), tool.name.clone());
        let kind = match change {
            Change::Started(args) => {
                payload.arguments_json = Some(args);
                let requested =
                    self.emit_tool(EnvelopeType::ACTION_CALL_REQUESTED, &payload, None)?;
                payload.arguments_json = None;
                let started = self.emit_tool(
                    EnvelopeType::ACTION_CALL_STARTED,
                    &payload,
                    Some(requested.id.clone()),
                )?;
                self.settlement.tools.0[index].wire = Some((id, started.id.clone()));
                events.extend([requested, started]);
                return Ok(());
            }
            Change::Progress(progress) => {
                payload.progress = Some(progress);
                EnvelopeType::ACTION_CALL_PROGRESS
            }
            Change::Ended { failed: true, .. } => {
                payload.error = Some(tool_failure("pi_tool_failed", "Pi tool execution failed"));
                EnvelopeType::ACTION_CALL_FAILED
            }
            Change::Ended {
                result,
                failed: false,
            } => {
                payload.result = Some(result);
                EnvelopeType::ACTION_CALL_COMPLETED
            }
        };
        events.push(self.emit_tool(kind, &payload, reply)?);
        Ok(())
    }

    fn tool_payload(&self, id: ToolCallId, name: String) -> ActionCallPayload {
        ActionCallPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            tool_call_id: id,
            requested_by: Some(ENDPOINT_ID.into()),
            execution_owner: "pi".into(),
            name,
            ..ActionCallPayload::default()
        }
    }

    fn emit_tool(
        &mut self,
        kind: EnvelopeType,
        payload: &ActionCallPayload,
        reply: Option<EnvelopeId>,
    ) -> Result<Envelope, Error> {
        let mut envelope = self.emit(kind, payload, self.runtime.now_ms())?;
        envelope.tool_call_id = Some(payload.tool_call_id.clone());
        envelope.in_reply_to = reply;
        Ok(envelope)
    }

    pub(crate) fn process_exit(&mut self, message: String) -> Result<Vec<Envelope>, Error> {
        let mut events = Vec::new();
        if !self.terminal {
            self.settle(
                Settlement::Failed {
                    code: "pi_process_exit",
                    message,
                    open_tools: OpenTools::Cancel,
                },
                &mut events,
            )?;
        }
        Ok(events)
    }

    fn settle(&mut self, settlement: Settlement, events: &mut Vec<Envelope>) -> Result<(), Error> {
        self.terminal = true;
        let open_tools = match &settlement {
            Settlement::Completed(_) => OpenTools::Fail,
            Settlement::Cancelled => OpenTools::Cancel,
            Settlement::Failed { open_tools, .. } => *open_tools,
        };
        let open: Vec<_> = self
            .settlement
            .tools
            .open()
            .filter_map(|tool| {
                tool.wire
                    .as_ref()
                    .map(|wire| (wire.clone(), tool.name.clone()))
            })
            .collect();
        for ((id, reply), name) in open {
            let mut payload = self.tool_payload(id, name);
            let kind = match open_tools {
                OpenTools::Cancel => EnvelopeType::ACTION_CALL_CANCELLED,
                OpenTools::Fail => {
                    payload.error = Some(tool_failure(
                        "pi_incomplete_tool",
                        "Pi run settled before tool completion",
                    ));
                    EnvelopeType::ACTION_CALL_FAILED
                }
            };
            events.push(self.emit_tool(kind, &payload, Some(reply))?);
        }
        let now = self.runtime.now_ms();
        let terminal = match settlement {
            Settlement::Completed(message) => match self.completed(message) {
                Ok(payload) => self.emit(EnvelopeType::RUN_COMPLETED, &payload, now),
                Err(error) => self.fail("pi_invalid_final_message", error, now),
            },
            Settlement::Failed { code, message, .. } => self.fail(code, message, now),
            Settlement::Cancelled => self.emit(
                EnvelopeType::RUN_CANCELLED,
                &RunCancelledPayload {
                    session_id: self.session_id.clone(),
                    run_id: self.run_id.clone(),
                    reason: "Pi settled after abort intent".into(),
                    ..RunCancelledPayload::default()
                },
                now,
            ),
        }?;
        events.push(terminal);
        Ok(())
    }

    fn completed(&self, message: FinalMessage) -> Result<RunCompletedPayload, String> {
        Ok(RunCompletedPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            final_response: Message {
                id: Some(self.message_id.clone()),
                role: MessageRole::ASSISTANT,
                content: final_content(&message.content, &self.deltas, &self.settlement.tools)?,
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
                settled_by: if code == "pi_process_exit" {
                    "inferred".into()
                } else {
                    String::new()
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

fn tool_failure(code: &str, message: &str) -> ProtocolError {
    ProtocolError {
        code: code.into(),
        message: message.into(),
        ..ProtocolError::default()
    }
}

fn final_content(
    content: &RawValue,
    deltas: &Deltas,
    tools: &RunTools,
) -> Result<MessageContent, String> {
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
            Some("toolCall") => {
                let tool = tools.reference(&block)?;
                let (id, _) = tool
                    .wire
                    .as_ref()
                    .ok_or("final content requires an emitted tool call")?;
                Ok(ContentPart {
                    part_type: ContentPartType::TOOL_CALL,
                    tool_call_id: Some(id.clone()),
                    name: tool.name.clone(),
                    arguments_json: block
                        .get("arguments")
                        .map(serde_json::value::to_raw_value)
                        .transpose()
                        .map_err(|error| error.to_string())?,
                    ..ContentPart::default()
                })
            }
            _ => Err("invalid final content block".into()),
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(MessageContent::from_parts(&parts))
}
