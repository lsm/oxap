use std::iter;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use oxap_adapter::journal::Journal;
use oxap_adapter::runtime::Runtime;
use oxap_adapter::{
    refuse_unadvertised_controls, BoxFuture, Error, EventStream, InteractionResolution, Recovery,
    ResumeRequest, Session as SessionContract, SubmitRequest,
};
use oxap_agent::{Cancel, Compaction, Config, Event, Run as LoopRun, Termination};
use oxap_protocol::*;
use oxap_provider::{
    ContentPart as LoopPart, Message as LoopMessage, Model, TextPart, ToolCall, ToolResult,
    UserContent,
};

use crate::adapter::{native_source, unadvertised, Execute, JOURNAL_CAPACITY};
use crate::RunEvents;

const SESSION_DROPPED: &str = "the session was dropped while the run was active";
const LOOP_STOPPED: &str = "the agent loop stopped without ending the run";

struct Active {
    run_id: RunId,
    submit_id: Option<EnvelopeId>,
    sequence: u64,
}

struct State {
    history: Vec<LoopMessage>,
    active: Option<Active>,
    submits: Vec<EnvelopeId>,
    settled: Vec<SettledRun>,
    closed: bool,
    updated_at_ms: i64,
}

struct Shared {
    id: SessionId,
    model_id: String,
    agent: Config,
    execute: Execute,
    runtime: Runtime,
    journal: Journal,
    cancel: Cancel,
    state: Mutex<State>,
}

pub(crate) struct Session(Arc<Shared>);

impl Session {
    pub(crate) fn new(id: SessionId, agent: Config, execute: Execute, runtime: Runtime) -> Self {
        Self(Arc::new(Shared {
            model_id: model_ref(&agent.model),
            agent: Config {
                session_id: Some(id.as_str().to_owned()),
                ..agent
            },
            id,
            execute,
            journal: Journal::new(JOURNAL_CAPACITY),
            cancel: Cancel::new(),
            state: Mutex::new(State {
                history: Vec::new(),
                active: None,
                submits: Vec::new(),
                settled: Vec::new(),
                closed: false,
                updated_at_ms: runtime.now_ms(),
            }),
            runtime,
        }))
    }

    fn start(&self, submit: SubmitRequest) -> Result<(MessageSubmitResponse, EventStream), Error> {
        let shared = &self.0;
        let prompt = shared.prompt_of(&submit.request)?;
        let mut state = shared.lock();
        if state.closed {
            return Err(Error::SessionClosed);
        }
        if state.active.is_some() {
            return Err(Error::RunActive);
        }
        let run_id: RunId = shared.runtime.new_id("run").into();
        let response = shared.admission(submit.request, run_id.clone());
        let stream = shared.journal.follow(run_id.as_str(), 0);
        let submit_id = Some(submit.envelope_id).filter(|id| !id.as_str().is_empty());
        state.submits.extend(submit_id.clone());
        state.active = Some(Active {
            run_id: run_id.clone(),
            submit_id,
            sequence: 0,
        });
        let mut prompts = state.history.clone();
        prompts.push(LoopMessage::User(UserContent::Text(prompt)));
        let mut events = RunEvents::new(
            shared.runtime.clone(),
            shared.id.clone(),
            run_id,
            shared.model_id.clone(),
        );
        shared.publish(&mut state, events.started());
        let shared = shared.clone();
        thread::spawn(move || shared.drive(events, prompts));
        Ok((response, stream))
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn prompt_of(&self, request: &MessageSubmitRequest) -> Result<String, Error> {
        refuse_unadvertised_controls(request, &[])?;
        if request.skill_choice.is_some() {
            return Err(unadvertised(FEATURE_SKILL_SELECTION));
        }
        if request.session_id.as_str().is_empty() || request.messages.is_empty() {
            return Err(Error::InvalidSubmission);
        }
        if request.session_id != self.id {
            return Err(Error::RunNotFound);
        }
        let prompt = user_text(&request.messages);
        if prompt.is_empty() {
            let reason = "adapter: the submission carries no user text";
            return Err(Error::InvalidSubmissionDetail(reason));
        }
        Ok(prompt)
    }

    fn admission(&self, request: MessageSubmitRequest, run_id: RunId) -> MessageSubmitResponse {
        let new_id = || self.runtime.new_id("message").into();
        MessageSubmitResponse {
            session_id: self.id.clone(),
            accepted: true,
            submission_id: self.runtime.new_id("submission").into(),
            requested_delivery: match request.delivery.is_empty() {
                true => RequestedDeliveryMode::AUTO,
                false => request.delivery,
            },
            effective_delivery: EffectiveDeliveryMode::START,
            delivery_resolution: "session_idle".into(),
            admission: Admission::STARTED,
            run_id: Some(run_id),
            status: RunStatus::RUNNING,
            model_id: self.model_id.clone(),
            message_ids: request
                .messages
                .into_iter()
                .map(|message| message.id.unwrap_or_else(new_id))
                .collect(),
            ..MessageSubmitResponse::default()
        }
    }

    fn drive(&self, mut events: RunEvents, prompts: Vec<LoopMessage>) {
        let run = LoopRun::start(self.cancel.clone(), self.agent.clone(), prompts);
        let mut history = Vec::new();
        let stopped = iter::once(Event::RunFailed(LOOP_STOPPED.into()));
        for event in run.events().iter().chain(stopped) {
            let ended = event.is_terminal();
            let asked = match &event {
                Event::ToolCallRequested(call) => Some(call.clone()),
                _ => None,
            };
            remember(&mut history, &event);
            let mut state = self.lock();
            if ended {
                state.history = std::mem::take(&mut history);
            }
            for envelope in events.project(uncancelled(event)) {
                self.publish(&mut state, envelope);
            }
            drop(state);
            if ended {
                break;
            }
            if let Some(call) = asked {
                let _cancelled_meanwhile = run.resolve_tool(&call.id, self.run_tool(&call));
            }
        }
    }

    fn run_tool(&self, call: &ToolCall) -> ToolResult {
        catch_unwind(AssertUnwindSafe(|| (self.execute)(call))).unwrap_or_else(|_| ToolResult {
            parts: vec![LoopPart::Text(TextPart {
                text: format!("the tool {:?} panicked", call.name),
            })],
            is_error: true,
            ..ToolResult::default()
        })
    }

    fn publish(&self, state: &mut State, envelope: Envelope) {
        let sequence = envelope.sequence.unwrap_or_default();
        let terminal = [EnvelopeType::RUN_COMPLETED, EnvelopeType::RUN_FAILED]
            .contains(&envelope.envelope_type);
        state.updated_at_ms = envelope.timestamp_ms.unwrap_or_default();
        if let Some(active) = &mut state.active {
            active.sequence = sequence;
        }
        if terminal {
            let settled = state.active.take().map(|active| SettledRun {
                run_id: active.run_id,
                sequence,
            });
            state.settled.extend(settled);
        }
        self.journal.append(envelope, terminal);
    }

    fn snapshot(&self) -> SessionState {
        let state = self.lock();
        let active = state.active.as_ref();
        SessionState {
            session_id: self.id.clone(),
            status: match (state.closed, active) {
                (true, _) => SessionStatus::CLOSED,
                (_, Some(_)) => SessionStatus::RUNNING,
                _ => SessionStatus::IDLE,
            },
            active_run_id: active.map(|run| run.run_id.clone()),
            active_runs: active.map(active_run).into_iter().collect(),
            current_model_id: self.model_id.clone(),
            updated_at_ms: state.updated_at_ms,
            sources: vec![native_source()],
            as_of: Some(SessionCapture {
                admitted_submit_requests: state.submits.clone(),
                settled: state.settled.clone(),
                ..SessionCapture::default()
            }),
            ..SessionState::default()
        }
    }

    fn close(&self) -> Result<(), Error> {
        let mut state = self.lock();
        if state.active.is_some() {
            return Err(Error::RunActive);
        }
        state.closed = true;
        Ok(())
    }
}

impl SessionContract for Session {
    fn submit(
        &self,
        request: SubmitRequest,
    ) -> BoxFuture<'_, (MessageSubmitResponse, EventStream)> {
        Box::pin(async move { self.start(request) })
    }

    fn state(&self) -> BoxFuture<'_, SessionState> {
        Box::pin(async { Ok(self.0.snapshot()) })
    }

    fn resolve(&self, _: InteractionResolution) -> BoxFuture<'_, ()> {
        Box::pin(async { Err(Error::InteractionNotFound) })
    }

    fn cancel(&self, _: RunId) -> BoxFuture<'_, RunCancelResponse> {
        Box::pin(async { Err(unadvertised("run.cancel")) })
    }

    fn resume(&self, _: ResumeRequest) -> BoxFuture<'_, (Recovery, EventStream)> {
        Box::pin(async { Err(unadvertised("run.replay")) })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async { self.0.close() })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.0.cancel.cancel();
    }
}

fn uncancelled(event: Event) -> Event {
    match event {
        Event::AgentEnd(result) if result.termination == Termination::Cancelled => {
            Event::RunFailed(SESSION_DROPPED.into())
        }
        event => event,
    }
}

fn remember(history: &mut Vec<LoopMessage>, event: &Event) {
    match event {
        Event::MessageEnd { message, .. } => history.push(message.clone()),
        Event::TurnEnd(reply) => history.push(LoopMessage::Assistant(reply.clone())),
        Event::CompactionEnd(Compaction::Completed { history: kept, .. }) => {
            history.clone_from(kept);
        }
        _ => {}
    }
}

fn active_run(run: &Active) -> ActiveRun {
    ActiveRun {
        run_id: run.run_id.clone(),
        status: RunStatus::RUNNING,
        relationship: RELATIONSHIP_PRIMARY.into(),
        as_of_sequence: Some(run.sequence),
        admitted_submit_requests: run.submit_id.clone().into_iter().collect(),
        ..ActiveRun::default()
    }
}

fn user_text(messages: &[Message]) -> String {
    let texts = messages
        .iter()
        .filter(|message| message.role == MessageRole::USER)
        .flat_map(|message| match message.content.text() {
            Some(text) => vec![text],
            None => message
                .content
                .parts()
                .unwrap_or_default()
                .into_iter()
                .filter(|part| part.part_type == ContentPartType::TEXT)
                .map(|part| part.text)
                .collect(),
        });
    let texts: Vec<String> = texts.filter(|text| !text.is_empty()).collect();
    texts.join("\n\n")
}

fn model_ref(model: &Model) -> String {
    let refused = |part: &str| part.is_empty() || part.contains(['/', '@', '%']);
    if refused(&model.provider) || refused(&model.api) || model.id.is_empty() {
        return String::new();
    }
    let id: String = model
        .id
        .bytes()
        .map(|byte| match byte {
            b'-' | b'.' | b'_' | b'~' => char::from(byte).to_string(),
            _ if byte.is_ascii_alphanumeric() => char::from(byte).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect();
    format!("{}/{}@{id}", model.provider, model.api)
}
