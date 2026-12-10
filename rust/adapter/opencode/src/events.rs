use oxap_adapter::{runtime::Runtime, Error};
use oxap_protocol::{
    ActionCallPayload, ContentDeltaPayload, ContentPart, Envelope, EnvelopeId, EnvelopeType,
    Message, MessageContent, MessageId, MessageRole, ProtocolError, RunCompletedPayload,
    RunFailedPayload, RunId, RunStartedPayload, RunStatus, SessionId, Usage,
};
use serde::Serialize;

use crate::adapter::ENDPOINT_ID;
use crate::native::RunObservation;

pub struct RunOutput {
    pub content: MessageContent,
    pub stop_reason: String,
    pub usage: Option<Usage>,
}

impl Default for RunOutput {
    fn default() -> Self {
        Self {
            content: MessageContent::from_text(""),
            stop_reason: "unknown".into(),
            usage: None,
        }
    }
}

#[derive(PartialEq, Eq)]
enum Phase {
    Pending,
    Running,
    Settled,
}

pub struct RunEvents {
    session_id: SessionId,
    run_id: RunId,
    inbox_id: String,
    message_id: MessageId,
    model_id: String,
    revision: String,
    runtime: Runtime,
    sequence: u64,
    phase: Phase,
}

impl RunEvents {
    pub fn new(
        session_id: SessionId,
        run_id: RunId,
        inbox_id: String,
        model_id: String,
        revision: String,
        runtime: Runtime,
    ) -> Self {
        Self {
            session_id,
            run_id,
            inbox_id,
            message_id: runtime.new_id("message").into(),
            model_id,
            revision,
            runtime,
            sequence: 0,
            phase: Phase::Pending,
        }
    }

    pub fn observe(
        &mut self,
        observation: RunObservation,
        output: &RunOutput,
    ) -> Result<Option<Envelope>, Error> {
        match (&self.phase, observation) {
            (Phase::Pending, RunObservation::InboxDelivered { inbox_id })
                if inbox_id == self.inbox_id =>
            {
                let now = self.runtime.now_ms();
                let payload = RunStartedPayload {
                    session_id: self.session_id.clone(),
                    run_id: self.run_id.clone(),
                    status: RunStatus::RUNNING,
                    model_id: self.model_id.clone(),
                    started_at_ms: now,
                    ..RunStartedPayload::default()
                };
                let event = self.emit(EnvelopeType::RUN_STARTED, &payload, now)?;
                self.phase = Phase::Running;
                Ok(Some(event))
            }
            (Phase::Pending, RunObservation::InboxCancelled { inbox_id })
                if inbox_id == self.inbox_id =>
            {
                self.fail(
                    "opencode_input_cancelled",
                    "OpenCode cancelled the input before delivering it".into(),
                    "",
                )
            }
            (Phase::Running, RunObservation::ExecutionSucceeded) => self.complete(output, ""),
            (Phase::Running, RunObservation::ExecutionFailed(failure)) => {
                self.fail("opencode_execution_failed", failure.message, "")
            }
            (Phase::Running, RunObservation::ExecutionInterrupted { reason }) => self.fail(
                "opencode_execution_interrupted",
                format!("OpenCode interrupted the execution: {reason}"),
                "",
            ),
            _ => Ok(None),
        }
    }

    pub(crate) fn complete_inferred(
        &mut self,
        output: &RunOutput,
    ) -> Result<Option<Envelope>, Error> {
        self.complete(output, "inferred")
    }

    fn complete(
        &mut self,
        output: &RunOutput,
        settled_by: &str,
    ) -> Result<Option<Envelope>, Error> {
        let payload = RunCompletedPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            final_response: Message {
                id: Some(self.message_id.clone()),
                role: MessageRole::ASSISTANT,
                content: output.content.clone(),
                ..Message::default()
            },
            stop_reason: output.stop_reason.clone(),
            usage: output.usage.clone(),
            settled_by: settled_by.into(),
            ..RunCompletedPayload::default()
        };
        self.settle(EnvelopeType::RUN_COMPLETED, &payload)
    }

    pub(crate) fn tool_payload(&self, name: String) -> ActionCallPayload {
        ActionCallPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            tool_call_id: self.runtime.new_id("tool-call").into(),
            requested_by: Some(ENDPOINT_ID.into()),
            execution_owner: "opencode-server".into(),
            name,
            ..ActionCallPayload::default()
        }
    }

    pub(crate) fn action(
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

    pub(crate) fn delta(&mut self, part: ContentPart) -> Result<Envelope, Error> {
        let payload = ContentDeltaPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            message_id: Some(self.message_id.clone()),
            part,
        };
        self.emit(EnvelopeType::CONTENT_DELTA, &payload, self.runtime.now_ms())
    }

    pub(crate) fn running(&self) -> bool {
        self.phase == Phase::Running
    }

    pub(crate) fn abort(&mut self, code: &str, message: String) -> Result<Option<Envelope>, Error> {
        self.fail(code, message, "inferred")
    }

    pub(crate) fn fail(
        &mut self,
        code: &str,
        message: String,
        settled_by: &str,
    ) -> Result<Option<Envelope>, Error> {
        self.fail_with_retry(code, message, settled_by, None)
    }

    pub(crate) fn fail_with_retry(
        &mut self,
        code: &str,
        message: String,
        settled_by: &str,
        retry_after_ms: Option<u64>,
    ) -> Result<Option<Envelope>, Error> {
        let payload = RunFailedPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            error: ProtocolError {
                code: code.into(),
                message,
                ..ProtocolError::default()
            },
            settled_by: settled_by.into(),
            retry_after_ms,
            ..RunFailedPayload::default()
        };
        self.settle(EnvelopeType::RUN_FAILED, &payload)
    }

    fn settle(
        &mut self,
        kind: EnvelopeType,
        payload: &impl Serialize,
    ) -> Result<Option<Envelope>, Error> {
        let event = self.emit(kind, payload, self.runtime.now_ms())?;
        self.phase = Phase::Settled;
        Ok(Some(event))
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
