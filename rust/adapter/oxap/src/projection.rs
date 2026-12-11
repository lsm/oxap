use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use oxap_adapter::gojson::reject_duplicate_keys;
use oxap_adapter::runtime::Runtime;
use oxap_adapter::CallResolution;
use oxap_agent::{Compaction, Event, Queue, RunResult, Termination, ToolUsage};
use oxap_protocol::*;
use oxap_provider::Message as LoopMessage;
use oxap_provider::{
    ArtifactReference, ContentPart as LoopPart, StopReason, ToolCall, ToolResult,
    Usage as LoopUsage,
};
use oxap_tools::permission::{Approval, Call};
use serde::Serialize;
use serde_json::value::{to_raw_value, RawValue};
use serde_json::{json, Value};

use crate::input::Prompt;
use crate::permission::{choices, grants};
use crate::provided;
use crate::{CAPABILITY_REVISION, ENDPOINT_ID, NATIVE_SOURCE};

pub(crate) struct Steer {
    pub(crate) submission_id: SubmissionId,
    pub(crate) request_id: EnvelopeId,
    pub(crate) message_ids: Vec<MessageId>,
}

type Refusal = (ResolveReason, Option<EnvelopeId>);

struct Provided {
    call: ToolCall,
    interaction_id: InteractionId,
    acknowledged: bool,
    settlement: Option<EnvelopeId>,
}

pub struct RunEvents {
    runtime: Runtime,
    session_id: SessionId,
    run_id: RunId,
    model_id: String,
    catalog: Arc<[ToolDefinition]>,
    provided_tools: Arc<[ToolDefinition]>,
    message_id: Option<MessageId>,
    open_call: Option<ToolCall>,
    provided: Vec<Provided>,
    cancelling: bool,
    open_request: Option<PermissionRequestedPayload>,
    open_input: Option<UserInputRequestedPayload>,
    sequence: u64,
    spent: LoopUsage,
    context_tokens: u64,
    choice: Option<ToolChoice>,
    steers: Vec<Steer>,
    owners: Arc<Mutex<VecDeque<bool>>>,
    after_tool: bool,
    compaction_id: Option<CompactionId>,
    trigger: Option<Trigger>,
}

impl RunEvents {
    pub fn new(runtime: Runtime, session_id: SessionId, run_id: RunId, model_id: String) -> Self {
        RunEvents {
            runtime,
            session_id,
            run_id,
            model_id,
            catalog: Arc::default(),
            provided_tools: Arc::default(),
            message_id: None,
            open_call: None,
            provided: Vec::new(),
            cancelling: false,
            open_request: None,
            open_input: None,
            sequence: 0,
            spent: LoopUsage::default(),
            context_tokens: 0,
            choice: None,
            steers: Vec::new(),
            owners: Arc::default(),
            after_tool: false,
            compaction_id: None,
            trigger: None,
        }
    }

    pub fn with_task_trigger(mut self, task_id: String) -> Self {
        self.trigger = Some(Trigger {
            kind: "background_task".into(),
            task_id,
            ..Trigger::default()
        });
        self
    }

    pub fn with_catalog(mut self, catalog: Arc<[ToolDefinition]>) -> Self {
        self.catalog = catalog;
        self
    }

    pub(crate) fn with_provided(mut self, provided: Arc<[ToolDefinition]>) -> Self {
        self.provided_tools = provided;
        self
    }

    pub(crate) fn with_choice(mut self, choice: Option<ToolChoice>) -> Self {
        self.choice = choice;
        self
    }

    pub(crate) fn admit_steer(&mut self, steer: Steer) {
        self.steers.push(steer);
    }

    pub(crate) fn steering(
        &self,
        host: Option<Queue>,
        guidance: Arc<Mutex<Vec<LoopMessage>>>,
    ) -> Queue {
        let owners = self.owners.clone();
        Arc::new(move || {
            let mut messages = host.as_ref().map(|queue| queue()).unwrap_or_default();
            let mut waiting = guidance.lock().unwrap_or_else(PoisonError::into_inner);
            let ours = std::mem::take(&mut *waiting);
            let mut owned = owners.lock().unwrap_or_else(PoisonError::into_inner);
            owned.extend(std::iter::repeat_n(false, messages.len()));
            owned.extend(std::iter::repeat_n(true, ours.len()));
            messages.extend(ours);
            messages
        })
    }

    pub(crate) fn pending_steers(&self) -> Vec<PendingSteer> {
        let pending = self.steers.iter().map(|steer| PendingSteer {
            submission_id: steer.submission_id.clone(),
            request_id: steer.request_id.clone(),
        });
        pending.collect()
    }

    pub fn started(&mut self) -> Envelope {
        let payload = RunStartedPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            status: RunStatus::RUNNING,
            model_id: self.model_id.clone(),
            started_at_ms: self.runtime.now_ms(),
            trigger: self.trigger.clone(),
        };
        self.event(EnvelopeType::RUN_STARTED, payload)
    }

    pub fn project(&mut self, event: Event) -> Vec<Envelope> {
        match event {
            Event::TextDelta(text) => self.delta(ContentPart {
                part_type: ContentPartType::TEXT,
                text,
                ..ContentPart::default()
            }),
            Event::ReasoningDelta(reasoning) => self.delta(ContentPart {
                part_type: ContentPartType::REASONING,
                reasoning,
                ..ContentPart::default()
            }),
            Event::ReplyEnd(usage) => vec![self.reply_end(&usage)],
            Event::TurnStart => {
                self.after_tool = false;
                Vec::new()
            }
            Event::MessageEnd { steering: true, .. } => self.steer_applied(),
            Event::MessageEnd {
                message: LoopMessage::ToolResult(_),
                ..
            } => {
                self.after_tool = true;
                Vec::new()
            }
            Event::ToolCallGated(_) | Event::ToolCallRequested(_) if self.cancelling => Vec::new(),
            Event::ToolCallGated(call) if self.provides(&call) => Vec::new(),
            Event::ToolCallRequested(call) if self.provides(&call) => self.provided_requested(call),
            Event::ToolCallRequested(call) if self.is_open(&call) => Vec::new(),
            Event::ToolCallGated(call) | Event::ToolCallRequested(call) => self.call_started(call),
            Event::ToolCallResolved { result, usage, .. } => match self.open_call.take() {
                Some(call) => vec![self.call_ended(&call, result, usage)],
                None => Vec::new(),
            },
            Event::ToolCallRefused {
                call,
                result,
                usage,
            } => self.refused(call, result, usage),
            Event::ContextUsage(tokens) => {
                self.context_tokens = tokens;
                Vec::new()
            }
            Event::ToolCallCancelled { .. } => self.cancel_open_call(),
            Event::CompactionStart => vec![self.compaction_started(CompactionReason::THRESHOLD)],
            Event::CompactionEnd(compaction) => match self.compaction_id.take() {
                Some(id) => vec![self.compaction_ended(id, compaction)],
                None => Vec::new(),
            },
            Event::AgentEnd(result) if result.termination == Termination::Cancelled => {
                self.cancelled("cancel confirmed")
            }
            Event::AgentEnd(result) => {
                let mut events = self.close_open();
                events.push(self.settled(&result));
                events
            }
            Event::RunFailed(reason) => {
                let mut events = self.close_open();
                events.push(self.failed(reason));
                events
            }
            _ => Vec::new(),
        }
    }

    pub(crate) fn cancelling(&mut self) -> Vec<Envelope> {
        self.cancelling = true;
        let mut events = vec![self.status(RunStatus::CANCELLING)];
        events.extend(self.cancel_open_call());
        events
    }

    fn status(&mut self, status: RunStatus) -> Envelope {
        let payload = RunStatusUpdatedPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            status,
            updated_at_ms: self.runtime.now_ms(),
            ..RunStatusUpdatedPayload::default()
        };
        self.event(EnvelopeType::RUN_STATUS_UPDATED, payload)
    }

    pub(crate) fn cancelled(&mut self, reason: &str) -> Vec<Envelope> {
        let mut events = self.close_open();
        let payload = RunCancelledPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            reason: reason.into(),
            usage: usage_of(&self.spent),
            ..RunCancelledPayload::default()
        };
        events.push(self.terminal(EnvelopeType::RUN_CANCELLED, payload));
        events
    }

    pub(crate) fn open_request(&self) -> Option<&PermissionRequestedPayload> {
        self.open_request.as_ref()
    }

    pub(crate) fn open_input(&self) -> Option<&UserInputRequestedPayload> {
        self.open_input.as_ref()
    }

    pub(crate) fn pending_interactions(&self) -> Vec<InteractionId> {
        let permission = self.open_request.iter().map(|asked| &asked.interaction_id);
        let input = self.open_input.iter().map(|asked| &asked.interaction_id);
        let open = self.open_provided().map(|call| &call.interaction_id);
        permission.chain(input).chain(open).cloned().collect()
    }

    pub(crate) fn acknowledged_interactions(&self) -> Vec<InteractionId> {
        let acknowledged = self.open_provided().filter(|call| call.acknowledged);
        acknowledged
            .map(|call| call.interaction_id.clone())
            .collect()
    }

    fn open_provided(&self) -> impl Iterator<Item = &Provided> {
        self.provided
            .iter()
            .filter(|call| call.settlement.is_none())
    }

    pub(crate) fn input_requested(
        &mut self,
        responder: &ParticipantId,
        prompt: Prompt,
    ) -> Vec<Envelope> {
        let asked = UserInputRequestedPayload {
            interaction_id: self.runtime.new_id("interaction").into(),
            requested_by: ENDPOINT_ID.into(),
            responded_by: responder.clone(),
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            tool_call_id: self.open_call.as_ref().map(|call| call.id.as_str().into()),
            title: prompt.title,
            questions: prompt.questions,
            ..UserInputRequestedPayload::default()
        };
        self.open_input = Some(asked.clone());
        let requested = Envelope {
            tool_call_id: asked.tool_call_id.clone(),
            ..self.event(EnvelopeType::USER_INPUT_REQUESTED, asked)
        };
        vec![requested, self.status(RunStatus::WAITING_FOR_INPUT)]
    }

    pub(crate) fn input_resolved(&mut self, answers: Option<Vec<InputAnswer>>) -> Vec<Envelope> {
        let Some(asked) = self.open_input.take() else {
            return Vec::new();
        };
        let resolved = UserInputResolvedPayload {
            interaction_id: asked.interaction_id,
            requested_by: asked.requested_by,
            responded_by: asked.responded_by,
            session_id: asked.session_id,
            run_id: asked.run_id,
            status: match answers {
                Some(_) => UserInputResolutionStatus::SUBMITTED,
                None => UserInputResolutionStatus::CANCELLED,
            },
            answers: answers.clone().unwrap_or_default(),
        };
        let resolved = Envelope {
            tool_call_id: asked.tool_call_id,
            ..self.event(EnvelopeType::USER_INPUT_RESOLVED, resolved)
        };
        match answers {
            Some(_) => vec![resolved, self.status(RunStatus::RUNNING)],
            None => vec![resolved],
        }
    }

    pub(crate) fn permission_requested(
        &mut self,
        responder: &ParticipantId,
        call: Call,
    ) -> Vec<Envelope> {
        let asked = PermissionRequestedPayload {
            interaction_id: self.runtime.new_id("interaction").into(),
            requested_by: ENDPOINT_ID.into(),
            responded_by: responder.clone(),
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            tool_call_id: self.open_call.as_ref().map(|call| call.id.as_str().into()),
            title: call.tool_name,
            choices: choices(),
            arguments_json: Some(json_or_string(&call.args_json)),
            ..PermissionRequestedPayload::default()
        };
        self.open_request = Some(asked.clone());
        let requested = Envelope {
            tool_call_id: asked.tool_call_id.clone(),
            ..self.event(EnvelopeType::ACTION_PERMISSION_REQUESTED, asked)
        };
        vec![requested, self.status(RunStatus::WAITING_FOR_INPUT)]
    }

    pub(crate) fn permission_resolved(
        &mut self,
        choice: Option<(&str, Approval)>,
    ) -> Vec<Envelope> {
        let Some(asked) = self.open_request.take() else {
            return Vec::new();
        };
        let resolved = PermissionResolvedPayload {
            interaction_id: asked.interaction_id,
            requested_by: asked.requested_by,
            responded_by: asked.responded_by,
            session_id: asked.session_id,
            run_id: asked.run_id,
            tool_call_id: asked.tool_call_id.clone(),
            outcome: match choice {
                Some(_) => InteractionOutcome::RESOLVED,
                None => InteractionOutcome::CANCELLED,
            },
            choice_id: choice.map(|(id, _)| id.into()).unwrap_or_default(),
            granted: choice.map(|(_, approval)| grants(approval)),
            reason: None,
        };
        let resolved = Envelope {
            tool_call_id: asked.tool_call_id,
            ..self.event(EnvelopeType::ACTION_PERMISSION_RESOLVED, resolved)
        };
        match choice {
            Some(_) => vec![resolved, self.status(RunStatus::RUNNING)],
            None => vec![resolved],
        }
    }

    fn close_open(&mut self) -> Vec<Envelope> {
        let mut events = self.cancel_open_call();
        events.extend(self.permission_resolved(None));
        events.extend(self.input_resolved(None));
        for steer in std::mem::take(&mut self.steers) {
            let dropped = RunSteerDroppedPayload {
                session_id: self.session_id.clone(),
                run_id: self.run_id.clone(),
                submission_id: steer.submission_id,
                request_id: steer.request_id,
                reason: ProtocolError {
                    code: "run_terminated".into(),
                    message: "the run ended before the guidance was applied".into(),
                    ..ProtocolError::default()
                },
            };
            events.push(self.event(EnvelopeType::RUN_STEER_DROPPED, dropped));
        }
        events
    }

    fn steer_applied(&mut self) -> Vec<Envelope> {
        let mut owned = self.owners.lock().unwrap_or_else(PoisonError::into_inner);
        let ours = owned.pop_front() == Some(true);
        drop(owned);
        if !ours || self.steers.is_empty() {
            return Vec::new();
        }
        let steer = self.steers.remove(0);
        let applied = RunSteerAppliedPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            submission_id: steer.submission_id,
            request_id: steer.request_id,
            message_ids: steer.message_ids,
            boundary: match self.after_tool {
                true => SteerBoundary::TOOL_RESULT,
                false => SteerBoundary::TURN,
            },
        };
        vec![self.event(EnvelopeType::RUN_STEER_APPLIED, applied)]
    }

    fn event(&mut self, kind: EnvelopeType, payload: impl Serialize) -> Envelope {
        self.sequence += 1;
        Envelope {
            sequence: Some(self.sequence),
            timestamp_ms: Some(self.runtime.now_ms()),
            session_id: Some(self.session_id.clone()),
            run_id: Some(self.run_id.clone()),
            capability_revision: Some(CAPABILITY_REVISION.into()),
            ..Envelope::new(kind, self.runtime.new_id("event"), &payload)
                .expect("run event payload serializes")
        }
    }

    fn message(&mut self) -> MessageId {
        self.message_id
            .get_or_insert_with(|| self.runtime.new_id("message").into())
            .clone()
    }

    fn delta(&mut self, part: ContentPart) -> Vec<Envelope> {
        if part.text.is_empty() && part.reasoning.is_empty() {
            return Vec::new();
        }
        let payload = ContentDeltaPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            message_id: Some(self.message()),
            part,
        };
        vec![self.event(EnvelopeType::CONTENT_DELTA, payload)]
    }

    fn reply_end(&mut self, usage: &LoopUsage) -> Envelope {
        for (sum, part) in [
            (&mut self.spent.input_tokens, usage.input_tokens),
            (&mut self.spent.output_tokens, usage.output_tokens),
            (&mut self.spent.cache_read_tokens, usage.cache_read_tokens),
            (&mut self.spent.cache_write_tokens, usage.cache_write_tokens),
        ] {
            *sum = sum.saturating_add(part);
        }
        let payload = ContentCompletedPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            message_id: self.message(),
            usage: usage_of(usage),
        };
        self.message_id = None;
        self.event(EnvelopeType::CONTENT_COMPLETED, payload)
    }

    fn call(&self, call: &ToolCall) -> ActionCallPayload {
        let listed = self.catalog.iter().find(|tool| tool.name == call.name);
        ActionCallPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            tool_call_id: call.id.as_str().into(),
            execution_owner: listed
                .map_or(ENDPOINT_ID, |tool| tool.execution_owner.as_str())
                .into(),
            source: listed.map_or(NATIVE_SOURCE, |tool| &tool.source).into(),
            name: call.name.clone(),
            ..ActionCallPayload::default()
        }
    }

    fn call_event(&mut self, kind: EnvelopeType, payload: ActionCallPayload) -> Envelope {
        Envelope {
            tool_call_id: Some(payload.tool_call_id.clone()),
            ..self.event(kind, payload)
        }
    }

    fn call_started(&mut self, call: ToolCall) -> Vec<Envelope> {
        let requested = ActionCallPayload {
            requested_by: Some(ENDPOINT_ID.into()),
            arguments_json: Some(json_or_string(&call.arguments)),
            ..self.call(&call)
        };
        let events = vec![
            self.call_event(EnvelopeType::ACTION_CALL_REQUESTED, requested),
            self.call_event(EnvelopeType::ACTION_CALL_STARTED, self.call(&call)),
        ];
        self.open_call = Some(call);
        events
    }

    fn is_open(&self, call: &ToolCall) -> bool {
        self.open_call
            .as_ref()
            .is_some_and(|open| open.id == call.id)
    }

    fn cancel_open_call(&mut self) -> Vec<Envelope> {
        let mut events = match self.open_call.take() {
            Some(call) => {
                vec![self.call_event(EnvelopeType::ACTION_CALL_CANCELLED, self.call(&call))]
            }
            None => Vec::new(),
        };
        let open = self
            .provided
            .iter()
            .position(|call| call.settlement.is_none());
        if let Some(index) = open {
            let cancelled = self.provided_payload(index, None);
            let event = self.call_event(EnvelopeType::ACTION_CALL_CANCELLED, cancelled);
            self.provided[index].settlement = Some(event.id.clone());
            events.push(event);
        }
        events
    }

    fn provides(&self, call: &ToolCall) -> bool {
        self.provided_tools
            .iter()
            .any(|tool| tool.name == call.name)
    }

    fn provided_payload(&self, index: usize, request_id: Option<EnvelopeId>) -> ActionCallPayload {
        let provided = &self.provided[index];
        let call = self.call(&provided.call);
        ActionCallPayload {
            interaction_id: Some(provided.interaction_id.clone()),
            requested_by: Some(ENDPOINT_ID.into()),
            responded_by: Some(call.execution_owner.clone()),
            request_id,
            ..call
        }
    }

    fn provided_requested(&mut self, call: ToolCall) -> Vec<Envelope> {
        let arguments_json = Some(json_or_string(&call.arguments));
        self.provided.push(Provided {
            call,
            interaction_id: self.runtime.new_id("interaction").into(),
            acknowledged: false,
            settlement: None,
        });
        let requested = ActionCallPayload {
            arguments_json,
            ..self.provided_payload(self.provided.len() - 1, None)
        };
        vec![self.call_event(EnvelopeType::ACTION_CALL_REQUESTED, requested)]
    }

    fn admit_call(&self, request: &ActionCallResolveRequest) -> Result<usize, Refusal> {
        let named = |call: &Provided| call.interaction_id == request.interaction_id;
        let found = self.provided.iter().position(named);
        let index = found
            .filter(|_| request.session_id == self.session_id && request.arm().is_some())
            .ok_or((ResolveReason::UNKNOWN_INTERACTION, None))?;
        let asked = self.provided_payload(index, None);
        if Some(&request.responded_by) != asked.responded_by.as_ref()
            || request.requested_by.as_str() != ENDPOINT_ID
            || request.tool_call_id != asked.tool_call_id
        {
            return Err((ResolveReason::WRONG_RESPONDER, None));
        }
        let call = &self.provided[index];
        if let Some(settlement) = &call.settlement {
            return Err((ResolveReason::ALREADY_RESOLVED, Some(settlement.clone())));
        }
        if request.started.is_some() && call.acknowledged {
            return Err((ResolveReason::REPEATED_ACKNOWLEDGEMENT, None));
        }
        Ok(index)
    }

    pub(crate) fn resolve_call(
        &mut self,
        resolution: CallResolution,
    ) -> (ActionCallResolveResponse, Vec<Envelope>, Option<ToolResult>) {
        let request = resolution.request;
        let mut answer = ActionCallResolveResponse {
            interaction_id: request.interaction_id.clone(),
            session_id: request.session_id.clone(),
            run_id: request.run_id.clone(),
            tool_call_id: request.tool_call_id.clone(),
            ..ActionCallResolveResponse::default()
        };
        let index = match self.admit_call(&request) {
            Ok(index) => index,
            Err((reason, settlement_id)) => {
                answer.reason = reason;
                answer.details = settlement_id.map(|settlement_id| ActionCallResolveDetails {
                    settlement_id: Some(settlement_id),
                });
                return (answer, Vec::new(), None);
            }
        };
        answer.accepted = true;
        let request_id = Some(resolution.request_id);
        let mut events = Vec::new();
        if !std::mem::replace(&mut self.provided[index].acknowledged, true) {
            let started = self.provided_payload(index, request_id.clone());
            events.push(self.call_event(EnvelopeType::ACTION_CALL_STARTED, started));
        }
        if request.started.is_some() {
            return (answer, events, None);
        }
        let result = provided::outcome(request.result.as_deref(), request.error.as_ref());
        let kind = match request.error {
            Some(_) => EnvelopeType::ACTION_CALL_FAILED,
            None => EnvelopeType::ACTION_CALL_COMPLETED,
        };
        let terminal = ActionCallPayload {
            result: request.result,
            error: request.error,
            ..self.provided_payload(index, request_id)
        };
        let event = self.call_event(kind, terminal);
        self.provided[index].settlement = Some(event.id.clone());
        events.push(event);
        (answer, events, Some(result))
    }

    fn refused(
        &mut self,
        mut call: ToolCall,
        result: ToolResult,
        usage: ToolUsage,
    ) -> Vec<Envelope> {
        if call.name.is_empty() || self.provides(&call) {
            return Vec::new();
        }
        if call.id.is_empty() {
            call.id = self.runtime.new_id("call");
        }
        let mut events = self.call_started(call.clone());
        self.open_call = None;
        events.push(self.call_ended(&call, result, usage));
        events
    }

    fn call_ended(&mut self, call: &ToolCall, result: ToolResult, usage: ToolUsage) -> Envelope {
        let text = result.parts.iter().find_map(|part| match part {
            LoopPart::Text(part) if !part.text.is_empty() => Some(part.text.clone()),
            _ => None,
        });
        let mut ours = serde_json::Map::new();
        if usage != ToolUsage::default() || !result.artifacts.is_empty() {
            ours.insert("tool_usage".into(), tool_usage(usage, &result.artifacts));
        }
        let mut event = self.call_outcome(call, result, text, &mut ours);
        if !ours.is_empty() {
            event.extensions.insert("oxap".into(), raw(&ours));
        }
        event
    }

    fn call_outcome(
        &mut self,
        call: &ToolCall,
        result: ToolResult,
        text: Option<String>,
        ours: &mut serde_json::Map<String, Value>,
    ) -> Envelope {
        if result.is_error {
            let error = ProtocolError {
                code: match self.choice.as_ref() {
                    Some(choice) if !choice.permits(&call.name, &[], false) => "refused_by_policy",
                    _ => "tool_failed",
                }
                .into(),
                message: text.unwrap_or_else(|| "the tool failed".into()),
                details: match result.details {
                    Some(Value::Object(details)) => details.into_iter().collect(),
                    _ => Default::default(),
                },
                ..ProtocolError::default()
            };
            let failed = ActionCallPayload {
                error: Some(error),
                ..self.call(call)
            };
            return self.call_event(EnvelopeType::ACTION_CALL_FAILED, failed);
        }
        let carried = match image_parts(&result.parts) {
            Some(parts) => raw(&parts),
            None => raw(&result.details.unwrap_or_else(|| json!({}))),
        };
        let completed = ActionCallPayload {
            result: Some(carried),
            ..self.call(call)
        };
        if let Some(text) = text {
            ours.insert("result_text".into(), text.into());
        }
        self.call_event(EnvelopeType::ACTION_CALL_COMPLETED, completed)
    }

    fn settled(&mut self, result: &RunResult) -> Envelope {
        let reply = &result.final_message;
        let text: String = reply
            .parts
            .iter()
            .filter_map(|part| match part {
                LoopPart::Text(part) => Some(part.text.as_str()),
                _ => None,
            })
            .collect();
        let stop_reason = match reply.stop_reason {
            StopReason::Error | StopReason::Aborted => return self.failed(text),
            StopReason::Stop => "end_turn",
            StopReason::Length => "max_tokens",
            StopReason::ToolUse => "tool_use",
            StopReason::ContentFilter => "content_filter",
        };
        let completed = RunCompletedPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            final_response: Message {
                role: MessageRole::ASSISTANT,
                content: MessageContent::from_text(&text),
                ..Message::default()
            },
            stop_reason: stop_reason.into(),
            model_id: self.model_id.clone(),
            usage: usage_of(&self.spent),
            ..RunCompletedPayload::default()
        };
        self.terminal(EnvelopeType::RUN_COMPLETED, completed)
    }

    pub(crate) fn compaction_started(&mut self, reason: CompactionReason) -> Envelope {
        let compaction_id: CompactionId = self.runtime.new_id("compaction").into();
        self.compaction_id = Some(compaction_id.clone());
        let started = RunCompactionStartedPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            compaction_id,
            reason,
            history_tokens: None,
        };
        self.event(EnvelopeType::RUN_COMPACTION_STARTED, started)
    }

    fn compaction_ended(
        &mut self,
        compaction_id: CompactionId,
        compaction: Compaction,
    ) -> Envelope {
        let mut ended = RunCompactionEndedPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            compaction_id,
            ..RunCompactionEndedPayload::default()
        };
        match compaction {
            Compaction::Completed { summary, .. } => {
                ended.outcome = CompactionOutcome::COMPLETED;
                ended.summary = Some(Message {
                    id: Some(self.runtime.new_id("message").into()),
                    role: MessageRole::ASSISTANT,
                    content: MessageContent::from_text(&summary),
                    ..Message::default()
                });
            }
            Compaction::Failed(reason) => {
                ended.outcome = CompactionOutcome::FAILED;
                ended.error = Some(ProtocolError {
                    code: "compaction_failed".into(),
                    message: reason,
                    retriable: Some(true),
                    ..ProtocolError::default()
                });
            }
            Compaction::Cancelled => ended.outcome = CompactionOutcome::CANCELLED,
        }
        self.event(EnvelopeType::RUN_COMPACTION_ENDED, ended)
    }

    pub(crate) fn compacted(&mut self, compaction: Compaction) -> Vec<Envelope> {
        let settled = match &compaction {
            Compaction::Completed { summary, .. } => Some(Ok(summary.clone())),
            Compaction::Failed(reason) => Some(Err(reason.clone())),
            Compaction::Cancelled => None,
        };
        let id = self.compaction_id.take().unwrap_or_default();
        let mut events = vec![self.compaction_ended(id, compaction)];
        match settled {
            None => events.extend(self.cancelled("cancel confirmed")),
            Some(Ok(summary)) => {
                let completed = RunCompletedPayload {
                    session_id: self.session_id.clone(),
                    run_id: self.run_id.clone(),
                    final_response: Message {
                        role: MessageRole::ASSISTANT,
                        content: MessageContent::from_text(&summary),
                        ..Message::default()
                    },
                    stop_reason: "compacted".into(),
                    model_id: self.model_id.clone(),
                    ..RunCompletedPayload::default()
                };
                events.push(self.terminal(EnvelopeType::RUN_COMPLETED, completed));
            }
            Some(Err(reason)) => {
                let failed = RunFailedPayload {
                    session_id: self.session_id.clone(),
                    run_id: self.run_id.clone(),
                    error: ProtocolError {
                        code: "compaction_failed".into(),
                        message: reason,
                        retriable: Some(true),
                        ..ProtocolError::default()
                    },
                    ..RunFailedPayload::default()
                };
                events.push(self.terminal(EnvelopeType::RUN_FAILED, failed));
            }
        }
        events
    }

    fn failed(&mut self, reason: String) -> Envelope {
        let message = match reason.as_str() {
            "" => "the agent loop ended in an error".into(),
            _ => reason,
        };
        let failed = RunFailedPayload {
            session_id: self.session_id.clone(),
            run_id: self.run_id.clone(),
            error: ProtocolError {
                code: "provider_error".into(),
                message,
                retriable: Some(false),
                ..ProtocolError::default()
            },
            usage: usage_of(&self.spent),
            ..RunFailedPayload::default()
        };
        self.terminal(EnvelopeType::RUN_FAILED, failed)
    }

    fn terminal(&mut self, kind: EnvelopeType, payload: impl Serialize) -> Envelope {
        let mut event = self.event(kind, payload);
        if self.context_tokens > 0 {
            let ours = raw(&json!({ "context_tokens": self.context_tokens }));
            event.extensions.insert("oxap".into(), ours);
        }
        event
    }
}

pub(crate) fn raw(value: &impl Serialize) -> Box<RawValue> {
    to_raw_value(value).expect("a JSON value serializes")
}

fn tool_usage(usage: ToolUsage, artifacts: &[ArtifactReference]) -> Value {
    let mut measured = json!({
        "raw_bytes": usage.raw_bytes,
        "returned_bytes": usage.returned_bytes,
        "estimated_tokens": usage.estimated_tokens,
        "artifacts": artifacts.len(),
    });
    if !artifacts.is_empty() {
        let refs = artifacts
            .iter()
            .map(|artifact| artifact.uri.as_deref().unwrap_or(&artifact.artifact_id));
        measured["artifact_refs"] = refs.collect::<Vec<_>>().join(", ").into();
    }
    measured
}

fn json_or_string(text: &str) -> Box<RawValue> {
    let text = if text.is_empty() { "{}" } else { text };
    if reject_duplicate_keys(text.as_bytes()).is_err() {
        return raw(&text);
    }
    RawValue::from_string(text.replace(['\n', '\r'], " ")).unwrap_or_else(|_| raw(&text))
}

fn image_parts(parts: &[LoopPart]) -> Option<Vec<ContentPart>> {
    let carried: Vec<ContentPart> = parts
        .iter()
        .filter_map(|part| match part {
            LoopPart::Text(part) => Some(ContentPart {
                part_type: ContentPartType::TEXT,
                text: part.text.clone(),
                ..ContentPart::default()
            }),
            LoopPart::Image(image) => Some(ContentPart {
                part_type: ContentPartType::IMAGE,
                image: Some(ImageContent {
                    data: image.data.clone(),
                    media_type: image.media_type.clone(),
                    ..ImageContent::default()
                }),
                ..ContentPart::default()
            }),
            _ => None,
        })
        .collect();
    let any = carried.iter().any(|part| part.image.is_some());
    any.then_some(carried)
}

fn usage_of(usage: &LoopUsage) -> Option<Usage> {
    let count = |tokens: u64| tokens.min(i64::MAX as u64);
    let cached = |tokens: u64| (tokens > 0).then(|| count(tokens));
    let total = usage
        .input_tokens
        .saturating_add(usage.output_tokens)
        .saturating_add(usage.cache_read_tokens)
        .saturating_add(usage.cache_write_tokens);
    (total > 0).then(|| Usage {
        input_tokens: Some(count(usage.input_tokens)),
        cache_read_input_tokens: cached(usage.cache_read_tokens),
        cache_write_input_tokens: cached(usage.cache_write_tokens),
        output_tokens: Some(count(usage.output_tokens)),
        total_tokens: Some(count(total)),
        ..Usage::default()
    })
}
