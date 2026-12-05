use std::collections::BTreeMap;
use std::fmt::Display;

use oxap_adapter::{gojson::zero, Error};
use oxap_protocol::{ActionCallPayload, Envelope, EnvelopeId, EnvelopeType, ProtocolError};
use serde::{de::IgnoredAny, Deserialize};
use serde_json::{value::RawValue, Value};

use crate::events::RunEvents;
use crate::native::{
    decode_data, Event, Raw, SessionError, TYPE_TOOL_CALLED, TYPE_TOOL_FAILED,
    TYPE_TOOL_INPUT_STARTED, TYPE_TOOL_PROGRESS, TYPE_TOOL_SUCCESS,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolFrame {
    #[serde(rename = "sessionID")]
    _session_id: String,
    #[serde(default, rename = "assistantMessageID", deserialize_with = "zero")]
    _message_id: String,
    #[serde(default, deserialize_with = "zero")]
    id: String,
    #[serde(default, deserialize_with = "zero")]
    name: String,
    input: Option<BTreeMap<String, Value>>,
    metadata: Raw,
    content: Option<Vec<Box<RawValue>>>,
    error: Option<SessionError>,
    #[serde(rename = "executed")]
    _executed: Option<bool>,
    #[serde(rename = "resultState")]
    _result_state: Option<IgnoredAny>,
    #[serde(rename = "native")]
    _native: Option<IgnoredAny>,
    #[serde(rename = "state")]
    _state: Option<IgnoredAny>,
}

struct Call {
    native_id: String,
    payload: ActionCallPayload,
    started: EnvelopeId,
    settled: bool,
}

#[derive(Default)]
pub(crate) struct Tools {
    names: BTreeMap<String, String>,
    calls: Vec<Call>,
}

pub(crate) struct ToolFailure {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl ToolFailure {
    fn invalid(error: impl Display) -> Self {
        Self {
            code: "opencode_invalid_tool_event",
            message: error.to_string(),
        }
    }

    fn lifecycle(message: &str) -> Self {
        Self {
            code: "opencode_invalid_tool_lifecycle",
            message: message.into(),
        }
    }
}

impl Tools {
    pub(crate) fn observe(
        &mut self,
        event: &Event,
        run: &mut RunEvents,
    ) -> Result<Vec<Envelope>, ToolFailure> {
        let kind = event.kind.as_str();
        if !matches!(
            kind,
            TYPE_TOOL_INPUT_STARTED
                | TYPE_TOOL_CALLED
                | TYPE_TOOL_PROGRESS
                | TYPE_TOOL_SUCCESS
                | TYPE_TOOL_FAILED
        ) {
            return Ok(Vec::new());
        }
        let frame: ToolFrame = decode_data(event).map_err(ToolFailure::invalid)?;
        if kind == TYPE_TOOL_INPUT_STARTED {
            self.names.insert(frame.id, frame.name);
            return Ok(Vec::new());
        }
        let mut frames = Vec::new();
        let name = self.names.get(&frame.id).filter(|name| !name.is_empty());
        let existing = self
            .calls
            .iter()
            .position(|call| call.native_id == frame.id);
        let index = match (existing, name) {
            (Some(_), _) if kind == TYPE_TOOL_CALLED => {
                return Err(ToolFailure::lifecycle("duplicate or foreign tool start"));
            }
            (Some(index), _) => index,
            (None, Some(name)) if kind != TYPE_TOOL_PROGRESS && !frame.id.is_empty() => {
                let args =
                    serde_json::value::to_raw_value(&frame.input).map_err(ToolFailure::invalid)?;
                let mut payload = run.tool_payload(name.clone());
                payload.arguments_json = Some(args);
                let requested = run
                    .action(EnvelopeType::ACTION_CALL_REQUESTED, &payload, None)
                    .map_err(ToolFailure::invalid)?;
                payload.arguments_json = None;
                let started = run
                    .action(
                        EnvelopeType::ACTION_CALL_STARTED,
                        &payload,
                        Some(requested.id.clone()),
                    )
                    .map_err(ToolFailure::invalid)?;
                let index = self.calls.len();
                self.calls.push(Call {
                    native_id: frame.id,
                    payload,
                    started: started.id.clone(),
                    settled: false,
                });
                frames.extend([requested, started]);
                index
            }
            (None, _) if kind == TYPE_TOOL_CALLED => return Ok(frames),
            (None, _) => {
                let message = if kind == TYPE_TOOL_PROGRESS {
                    "tool progress without active start"
                } else {
                    "tool end without active start"
                };
                return Err(ToolFailure::lifecycle(message));
            }
        };
        let call = &mut self.calls[index];
        if kind == TYPE_TOOL_CALLED {
            return Ok(frames);
        }
        if call.settled {
            let message = if kind == TYPE_TOOL_PROGRESS {
                "tool progress without active start"
            } else {
                "duplicate or foreign tool end"
            };
            return Err(ToolFailure::lifecycle(message));
        }
        let mut payload = call.payload.clone();
        let event_type = match kind {
            TYPE_TOOL_PROGRESS => {
                payload.progress = frame.metadata;
                EnvelopeType::ACTION_CALL_PROGRESS
            }
            TYPE_TOOL_SUCCESS => {
                payload.result = Some(
                    serde_json::value::to_raw_value(&frame.content)
                        .map_err(ToolFailure::invalid)?,
                );
                call.settled = true;
                EnvelopeType::ACTION_CALL_COMPLETED
            }
            TYPE_TOOL_FAILED => {
                payload.error = Some(tool_error(
                    "opencode_tool_failed",
                    frame.error.unwrap_or_default().message,
                ));
                call.settled = true;
                EnvelopeType::ACTION_CALL_FAILED
            }
            _ => unreachable!(),
        };
        frames.push(
            run.action(event_type, &payload, Some(call.started.clone()))
                .map_err(ToolFailure::invalid)?,
        );
        Ok(frames)
    }

    pub(crate) fn settle(
        &mut self,
        run: &mut RunEvents,
        cancelled: bool,
    ) -> Result<Vec<Envelope>, Error> {
        self.calls
            .iter_mut()
            .filter(|call| !call.settled)
            .map(|call| {
                let mut payload = call.payload.clone();
                let kind = if cancelled {
                    EnvelopeType::ACTION_CALL_CANCELLED
                } else {
                    payload.error = Some(tool_error(
                        "incomplete_tool",
                        "OpenCode run settled with an unfinished tool".into(),
                    ));
                    EnvelopeType::ACTION_CALL_FAILED
                };
                call.settled = true;
                run.action(kind, &payload, Some(call.started.clone()))
            })
            .collect()
    }
}

fn tool_error(code: &str, message: String) -> ProtocolError {
    ProtocolError {
        code: code.into(),
        message,
        ..ProtocolError::default()
    }
}
