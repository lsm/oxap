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

use crate::adapter::{native_source, unadvertised, Execute, JOURNAL_CAPACITY, QUEUE_CAPACITY};
use crate::RunEvents;

const SESSION_DROPPED: &str = "the session was dropped while the run was active";
const LOOP_STOPPED: &str = "the agent loop stopped without ending the run";

struct Run {
    id: RunId,
    submit_id: EnvelopeId,
    prompt: String,
    status: RunStatus,
    sequence: u64,
}

impl Run {
    fn queued(&self) -> bool {
        self.status == RunStatus::QUEUED
    }

    fn live(&self) -> bool {
        self.queued() || self.status == RunStatus::RUNNING
    }
}

struct Placement {
    busy: bool,
    queued: bool,
}

struct Turn {
    index: usize,
    events: RunEvents,
    abandoned: bool,
}

enum Outcome {
    Ended(Box<Event>, Vec<LoopMessage>),
    Abandoned,
}

struct State {
    history: Vec<LoopMessage>,
    runs: Vec<Run>,
    closed: bool,
    updated_at_ms: i64,
}

impl State {
    fn busy(&self) -> bool {
        self.runs.iter().any(Run::live)
    }

    fn place(&self, requested: &RequestedDeliveryMode) -> Result<Placement, Error> {
        if self.closed {
            return Err(Error::SessionClosed);
        }
        let busy = self.busy();
        let queued = busy || *requested == RequestedDeliveryMode::QUEUE;
        let waiting = self.runs.iter().filter(|run| run.queued()).count();
        if queued && waiting >= QUEUE_CAPACITY {
            return Err(Error::RunActive);
        }
        Ok(Placement { busy, queued })
    }

    fn replayable(&self, request: &ResumeRequest) -> Result<&Run, Error> {
        if self.closed {
            return Err(Error::SessionClosed);
        }
        let found = self.runs.iter().find(|run| run.id == request.run_id);
        let run = found.ok_or(Error::RunNotFound)?;
        if request.after_sequence > run.sequence {
            return Err(Error::ReplayCursorFuture);
        }
        Ok(run)
    }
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
                runs: Vec::new(),
                closed: false,
                updated_at_ms: runtime.now_ms(),
            }),
            runtime,
        }))
    }

    fn admit(&self, submit: SubmitRequest) -> Result<(MessageSubmitResponse, EventStream), Error> {
        let shared = &self.0;
        let prompt = shared.prompt_of(&submit.request)?;
        let mut state = shared.lock();
        let placement = state.place(&submit.request.delivery)?;
        let id: RunId = shared.runtime.new_id("run").into();
        let response = shared.admission(submit.request, id.clone(), &placement);
        let stream = shared.journal.follow(id.as_str(), 0);
        state.runs.push(Run {
            id,
            submit_id: submit.envelope_id,
            prompt,
            status: RunStatus::QUEUED,
            sequence: 0,
        });
        state.updated_at_ms = shared.runtime.now_ms();
        if !placement.busy {
            let started = match placement.queued {
                true => None,
                false => shared.promote(&mut state),
            };
            let shared = shared.clone();
            thread::spawn(move || shared.work(started));
        }
        Ok((response, stream))
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn prompt_of(&self, request: &MessageSubmitRequest) -> Result<String, Error> {
        refuse_unadvertised_controls(request, &[FEATURE_DELIVERY_QUEUE])?;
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

    fn admission(
        &self,
        request: MessageSubmitRequest,
        run_id: RunId,
        placement: &Placement,
    ) -> MessageSubmitResponse {
        let (effective_delivery, admission, status) = if placement.queued {
            let delivery = EffectiveDeliveryMode::QUEUE;
            (delivery, Admission::QUEUED, RunStatus::QUEUED)
        } else {
            let delivery = EffectiveDeliveryMode::START;
            (delivery, Admission::STARTED, RunStatus::RUNNING)
        };
        let resolution = if placement.busy {
            "session_busy"
        } else {
            "session_idle"
        };
        let new_id = || self.runtime.new_id("message").into();
        MessageSubmitResponse {
            session_id: self.id.clone(),
            accepted: true,
            submission_id: self.runtime.new_id("submission").into(),
            requested_delivery: match request.delivery.is_empty() {
                true => RequestedDeliveryMode::AUTO,
                false => request.delivery,
            },
            effective_delivery,
            delivery_resolution: resolution.into(),
            admission,
            run_id: Some(run_id),
            status,
            model_id: self.model_id.clone(),
            message_ids: request
                .messages
                .into_iter()
                .map(|message| message.id.unwrap_or_else(new_id))
                .collect(),
            ..MessageSubmitResponse::default()
        }
    }

    fn promote(&self, state: &mut State) -> Option<Turn> {
        let index = state.runs.iter().position(Run::queued)?;
        let mut events = RunEvents::new(
            self.runtime.clone(),
            self.id.clone(),
            state.runs[index].id.clone(),
            self.model_id.clone(),
        );
        let abandoned = self.cancel.is_cancelled();
        if !abandoned {
            self.publish(state, index, vec![events.started()]);
        }
        Some(Turn {
            index,
            events,
            abandoned,
        })
    }

    fn work(&self, started: Option<Turn>) {
        let mut next = started.or_else(|| self.promote(&mut self.lock()));
        while let Some(mut turn) = next {
            let outcome = match turn.abandoned {
                true => Outcome::Abandoned,
                false => self.drive(&mut turn),
            };
            next = self.settle(turn, outcome);
        }
    }

    fn drive(&self, turn: &mut Turn) -> Outcome {
        let prompts = self.prompts(turn.index);
        let run = LoopRun::start(self.cancel.clone(), self.agent.clone(), prompts);
        let mut history = Vec::new();
        for event in run.events() {
            if event.is_terminal() {
                return Outcome::Ended(Box::new(event), history);
            }
            remember(&mut history, &event);
            let asked = asked(&event);
            let envelopes = turn.events.project(event);
            self.publish(&mut self.lock(), turn.index, envelopes);
            if let Some(call) = asked {
                let _cancelled_meanwhile = run.resolve_tool(&call.id, self.run_tool(&call));
            }
        }
        let stopped = Event::RunFailed(LOOP_STOPPED.into());
        Outcome::Ended(Box::new(stopped), history)
    }

    fn settle(&self, mut turn: Turn, outcome: Outcome) -> Option<Turn> {
        let mut state = self.lock();
        let end = match outcome {
            Outcome::Ended(event, history) => {
                state.history = history;
                uncancelled(*event)
            }
            Outcome::Abandoned => Event::RunFailed(SESSION_DROPPED.into()),
        };
        self.publish(&mut state, turn.index, turn.events.project(end));
        self.promote(&mut state)
    }

    fn prompts(&self, index: usize) -> Vec<LoopMessage> {
        let mut state = self.lock();
        let prompt = std::mem::take(&mut state.runs[index].prompt);
        let mut prompts = state.history.clone();
        prompts.push(LoopMessage::User(UserContent::Text(prompt)));
        prompts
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

    fn publish(&self, state: &mut State, index: usize, envelopes: Vec<Envelope>) {
        for envelope in envelopes {
            let run = &mut state.runs[index];
            run.sequence = envelope.sequence.unwrap_or_default();
            if let Some(status) = status_after(&envelope.envelope_type) {
                run.status = status;
            }
            state.updated_at_ms = envelope.timestamp_ms.unwrap_or_default();
            self.journal.append(envelope, !run.live());
        }
    }

    fn snapshot(&self, state: &State) -> SessionState {
        let live = || state.runs.iter().filter(|run| run.live());
        let running = live().find(|run| !run.queued());
        let first_place = if running.is_some() { 0 } else { 1 };
        let settled = state.runs.iter().filter(|run| !run.live());
        let mut submits: Vec<EnvelopeId> = Vec::new();
        for id in state.runs.iter().filter_map(submit_of) {
            if !submits.contains(&id) {
                submits.push(id);
            }
        }
        SessionState {
            session_id: self.id.clone(),
            status: match (state.closed, running) {
                (true, _) => SessionStatus::CLOSED,
                (_, Some(_)) => SessionStatus::RUNNING,
                _ if state.busy() => SessionStatus::QUEUED,
                _ => SessionStatus::IDLE,
            },
            active_run_id: running.map(|run| run.id.clone()),
            active_runs: live().zip(first_place..).map(active_run).collect(),
            current_model_id: self.model_id.clone(),
            updated_at_ms: state.updated_at_ms,
            sources: vec![native_source()],
            as_of: Some(SessionCapture {
                admitted_submit_requests: submits,
                settled: settled
                    .map(|run| SettledRun {
                        run_id: run.id.clone(),
                        sequence: run.sequence,
                    })
                    .collect(),
                ..SessionCapture::default()
            }),
            ..SessionState::default()
        }
    }

    fn replay(&self, request: ResumeRequest) -> Result<(Recovery, EventStream), Error> {
        let state = self.lock();
        let run = state.replayable(&request)?;
        let (recovery, stream) = self.journal.resume(
            self.snapshot(&state),
            run.id.as_str(),
            request.after_sequence,
            run.sequence,
        );
        match recovery.replay_gap {
            Some(gap) => Err(Error::ReplayGap(gap)),
            None => Ok((recovery, stream)),
        }
    }

    fn close(&self) -> Result<(), Error> {
        let mut state = self.lock();
        if state.busy() {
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
        Box::pin(async move { self.admit(request) })
    }

    fn state(&self) -> BoxFuture<'_, SessionState> {
        Box::pin(async { Ok(self.0.snapshot(&self.0.lock())) })
    }

    fn resolve(&self, _: InteractionResolution) -> BoxFuture<'_, ()> {
        Box::pin(async { Err(Error::InteractionNotFound) })
    }

    fn cancel(&self, _: RunId) -> BoxFuture<'_, RunCancelResponse> {
        Box::pin(async { Err(unadvertised("run.cancel")) })
    }

    fn resume(&self, request: ResumeRequest) -> BoxFuture<'_, (Recovery, EventStream)> {
        Box::pin(async move { self.0.replay(request) })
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

fn status_after(kind: &EnvelopeType) -> Option<RunStatus> {
    let statuses = [
        (EnvelopeType::RUN_STARTED, RunStatus::RUNNING),
        (EnvelopeType::RUN_COMPLETED, RunStatus::COMPLETED),
        (EnvelopeType::RUN_FAILED, RunStatus::FAILED),
    ];
    let found = statuses.into_iter().find(|(named, _)| named == kind);
    found.map(|(_, status)| status)
}

fn asked(event: &Event) -> Option<ToolCall> {
    match event {
        Event::ToolCallRequested(call) => Some(call.clone()),
        _ => None,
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

fn submit_of(run: &Run) -> Option<EnvelopeId> {
    (!run.submit_id.as_str().is_empty()).then(|| run.submit_id.clone())
}

fn active_run((run, place): (&Run, i64)) -> ActiveRun {
    ActiveRun {
        run_id: run.id.clone(),
        status: run.status.clone(),
        relationship: RELATIONSHIP_PRIMARY.into(),
        queue_position: run.queued().then_some(place),
        as_of_sequence: Some(run.sequence),
        admitted_submit_requests: submit_of(run).into_iter().collect(),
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
