use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use crossbeam_channel::{bounded, select, Receiver, Sender};
use oxap_adapter::journal::{closed, Journal};
use oxap_adapter::runtime::Runtime;
use oxap_adapter::{
    refuse_unadvertised_controls, refuse_unadvertised_live_settings, BoxFuture, CallResolution,
    CallResolver, Catalog, CompactRequest, Error, EventStream, InteractionResolution, ModelLister,
    ModelSwitcher, Recovery, ResumeRequest, Session as SessionContract, SessionEvents,
    SettingsUpdater, SubmitRequest, TaskCanceller, TaskOutputReader, ToolCatalog, ToolLister,
    UnsupportedControl, CONTROL_UNADVERTISED, CONTROL_UNSATISFIABLE, STEER_NOT_STEERABLE,
    STEER_NO_ACTIVE_RUN, STEER_NO_MODEL_TURN, STEER_QUEUED, STEER_TERMINAL, STEER_UNKNOWN_TARGET,
};
use oxap_agent::{
    Cancel, Compaction, Compactor, Config, Event, Gate, Run as LoopRun, Summarizer, Termination,
};
use oxap_protocol::*;
use oxap_provider::{
    ContentPart as LoopPart, Message as LoopMessage, Model, TextPart, ToolCall, ToolResult,
    UserContent,
};
use oxap_tools::artifact::ArtifactStore;
use oxap_tools::jobs::{Cause, Error as JobError, Jobs, Notice, Status, Task};
use oxap_tools::permission::{Approval, Operation};
use oxap_tools::tool::execute_job;

use crate::adapter::{
    descriptor, unadvertised, Adapter, Execute, JOURNAL_CAPACITY, QUEUE_CAPACITY,
};
use crate::input;
use crate::permission::{decide, Ask};
use crate::projection::Steer;
use crate::saved::{self, not_kept, Recorder, Store};
use crate::settings::{level, Settings};
use crate::tools::SessionTools;
use crate::{RunEvents, CAPABILITY_REVISION};

const SESSION_DROPPED: &str = "the session was dropped while the run was active";
const SUMMARY_ABORTED: &str = "the provider aborted the summary";
const LOOP_STOPPED: &str = "the agent loop stopped without ending the run";
const NOTHING_TO_COMPACT: &str = "the session has no history to compact";
const ENDED_TASK_CAPACITY: usize = 256;

struct Origin {
    task_id: String,
    run_id: RunId,
    ended: bool,
}

struct Run {
    id: RunId,
    submit_id: EnvelopeId,
    prompt: String,
    status: RunStatus,
    sequence: u64,
    events: RunEvents,
    model: Model,
    cancel: Cancel,
    answer: Option<Answer>,
    settle: Option<Sender<ToolResult>>,
    choice: Option<ToolChoice>,
    guidance: Arc<Mutex<Vec<LoopMessage>>>,
    admitted_steers: Vec<EnvelopeId>,
    compaction: Option<String>,
}

impl Run {
    fn queued(&self) -> bool {
        self.status == RunStatus::QUEUED
    }

    fn live(&self) -> bool {
        self.queued() || self.executing()
    }

    fn executing(&self) -> bool {
        [
            RunStatus::RUNNING,
            RunStatus::WAITING_FOR_INPUT,
            RunStatus::CANCELLING,
        ]
        .contains(&self.status)
    }

    fn stop(&mut self) {
        self.cancel.cancel();
        self.answer = None;
        self.settle = None;
    }
}

enum Answer {
    Permission(Sender<Approval>),
    Input(Sender<Vec<InputAnswer>>),
}

struct Placement {
    busy: bool,
    queued: bool,
}

struct Turn {
    index: usize,
    cancel: Cancel,
    abandoned: bool,
}

enum Heard {
    Loop(Event),
    Ask(Ask),
}

enum Outcome {
    Ended(Box<Event>, Vec<LoopMessage>),
    Compacted(Compaction),
    Abandoned,
    Withdrawn,
}

enum Cancellation {
    Withdraw,
    Stop,
    Underway(RunStatus),
}

struct State {
    model: Model,
    settings: Settings,
    history: Vec<LoopMessage>,
    recovered: bool,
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

    fn steerable(&self, target: &RunId) -> Result<usize, &'static str> {
        let (index, unknown) = match target.as_str() {
            "" => (
                self.runs.iter().position(Run::executing),
                STEER_NO_ACTIVE_RUN,
            ),
            _ => (
                self.runs.iter().position(|run| run.id == *target),
                STEER_UNKNOWN_TARGET,
            ),
        };
        let index = index.ok_or(unknown)?;
        let run = &self.runs[index];
        match () {
            _ if !run.live() => Err(STEER_TERMINAL),
            _ if run.status == RunStatus::CANCELLING => Err(STEER_NOT_STEERABLE),
            _ if run.compaction.is_some() => Err(STEER_NO_MODEL_TURN),
            _ if run.queued() => Err(STEER_QUEUED),
            _ => Ok(index),
        }
    }

    fn cancellation(&self, run_id: &RunId) -> Result<(usize, Cancellation), Error> {
        if self.closed {
            return Err(Error::SessionClosed);
        }
        let found = self.runs.iter().position(|run| run.id == *run_id);
        let index = found.ok_or(Error::RunNotFound)?;
        let run = &self.runs[index];
        let underway = [RunStatus::CANCELLING, RunStatus::CANCELLED].contains(&run.status);
        let cancellation = if underway {
            Cancellation::Underway(run.status.clone())
        } else if run.queued() {
            Cancellation::Withdraw
        } else if run.live() {
            Cancellation::Stop
        } else {
            return Err(Error::RunAlreadyTerminal {
                run_id: Some(run_id.clone()),
                status: Some(run.status.clone()),
            });
        };
        Ok((index, cancellation))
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
    responder: ParticipantId,
    asks_input: bool,
    asked: Receiver<Ask>,
    models: Vec<Model>,
    own_provider: String,
    agent: Config,
    tools: SessionTools,
    execute: Execute,
    jobs: Arc<Jobs>,
    events: Mutex<Option<SessionEvents>>,
    origins: Mutex<Vec<Origin>>,
    store: Option<Arc<ArtifactStore>>,
    runtime: Runtime,
    journal: Journal,
    dropped: Cancel,
    saved: Option<(Store, Arc<Mutex<Recorder>>)>,
    holding: AtomicBool,
    state: Mutex<State>,
}

pub(crate) struct Session(Arc<Shared>);

impl Session {
    pub(crate) fn new(
        id: SessionId,
        responder: ParticipantId,
        agent: Config,
        settings: Settings,
        tools: SessionTools,
        asked: Receiver<Ask>,
        host: &Adapter,
    ) -> Self {
        let runtime = host.runtime.clone();
        let model = agent.model.clone();
        let saved = host.session_store.clone().and_then(|store| {
            let recorder = Recorder::new(&store.dir, id.as_str())?;
            Some((store, Arc::new(Mutex::new(recorder))))
        });
        let shared = Arc::new(Shared {
            models: host.catalog(),
            own_provider: host.agent.model.provider.clone(),
            agent: Config {
                session_id: Some(id.as_str().to_owned()),
                ..agent
            },
            id,
            responder,
            tools,
            asks_input: settings.asks_input,
            asked,
            execute: host.execute.clone(),
            jobs: Arc::new(Jobs::new()),
            events: Mutex::default(),
            origins: Mutex::default(),
            store: host.store.clone(),
            journal: Journal::new(JOURNAL_CAPACITY),
            dropped: Cancel::new(),
            saved,
            holding: AtomicBool::new(false),
            state: Mutex::new(State {
                model,
                settings,
                history: Vec::new(),
                recovered: false,
                runs: Vec::new(),
                closed: false,
                updated_at_ms: runtime.now_ms(),
            }),
            runtime,
        });
        let woken = Arc::downgrade(&shared);
        shared.jobs.set_ready(Some(Arc::new(move || {
            if let Some(shared) = woken.upgrade() {
                shared.settle_tasks();
                shared.wake();
            }
        })));
        Self(shared)
    }

    pub(crate) fn reopened(self, history: Vec<LoopMessage>) -> Self {
        let mut state = self.0.lock();
        state.history = history;
        state.recovered = true;
        drop(state);
        self
    }

    fn admit(&self, submit: SubmitRequest) -> Result<(MessageSubmitResponse, EventStream), Error> {
        let shared = &self.0;
        let (prompt, choice) = shared.prompt_of(&submit.request)?;
        let mut state = shared.lock();
        if submit.request.delivery == RequestedDeliveryMode::STEER {
            return shared.steer(&mut state, prompt, submit);
        }
        let placement = state.place(&submit.request.delivery)?;
        let model = match &submit.request.model_id {
            Some(wanted) => listed(&shared.models, wanted)?,
            None => state.model.clone(),
        };
        let model_id = submit.request.model_id.clone();
        let model_id = model_id.unwrap_or_else(|| model_ref(&model));
        let id: RunId = shared.runtime.new_id("run").into();
        let response = shared.admission(submit.request, id.clone(), model_id.clone(), &placement);
        let stream = shared.journal.follow(id.as_str(), 0);
        let mut run = shared.queued(id, model, model_id, prompt);
        run.events = run.events.with_choice(choice.clone());
        run.choice = choice;
        run.submit_id = submit.envelope_id;
        state.runs.push(run);
        self.enqueue(&mut state, &placement);
        Ok((response, stream))
    }

    fn compact(
        &self,
        compact: CompactRequest,
    ) -> Result<(SessionCompactResponse, EventStream), Error> {
        let shared = &self.0;
        let request = compact.request;
        let delivery = match request.delivery.is_empty() {
            true => RequestedDeliveryMode::AUTO,
            false => request.delivery,
        };
        if ![RequestedDeliveryMode::AUTO, RequestedDeliveryMode::QUEUE].contains(&delivery) {
            return Err(Error::UnsupportedControl(Box::new(UnsupportedControl {
                feature: format!("session.message.delivery.{}", delivery.as_str()),
                reason: CONTROL_UNADVERTISED,
                detail: "a compaction takes auto or queue delivery".into(),
                ..UnsupportedControl::default()
            })));
        }
        if request.continue_after {
            return Err(Error::UnsupportedControl(Box::new(UnsupportedControl {
                feature: FEATURE_SESSION_COMPACT.into(),
                reason: CONTROL_UNSATISFIABLE,
                field: "continue".into(),
                detail: "a compaction run ends with the compaction".into(),
                ..UnsupportedControl::default()
            })));
        }
        if request.session_id.as_str().is_empty() {
            return Err(Error::InvalidSubmission);
        }
        if request.session_id != shared.id {
            return Err(Error::RunNotFound);
        }
        let mut state = shared.lock();
        let placement = state.place(&delivery)?;
        let focus = request.focus.unwrap_or_default();
        let model = state.model.clone();
        let summarizer = shared.summarizer_on(&state, &model, &focus);
        if !placement.busy && !summarizer.due(&state.history) {
            return Err(Error::InvalidSubmissionDetail(NOTHING_TO_COMPACT));
        }
        let model_id = model_ref(&model);
        let id: RunId = shared.runtime.new_id("run").into();
        let (effective_delivery, admission, status, resolution) = placed(&placement);
        let response = SessionCompactResponse {
            session_id: shared.id.clone(),
            accepted: true,
            submission_id: shared.runtime.new_id("submission").into(),
            requested_delivery: delivery,
            effective_delivery,
            delivery_resolution: resolution.into(),
            admission,
            run_id: Some(id.clone()),
            status,
        };
        let stream = shared.journal.follow(id.as_str(), 0);
        let events = RunEvents::new(
            shared.runtime.clone(),
            shared.id.clone(),
            id.clone(),
            model_id,
        );
        state.runs.push(Run {
            events: events.with_catalog(shared.tools.catalog.clone()),
            model,
            cancel: Cancel::new(),
            answer: None,
            settle: None,
            choice: None,
            guidance: Arc::default(),
            admitted_steers: Vec::new(),
            compaction: Some(focus),
            id,
            submit_id: EnvelopeId::default(),
            prompt: String::new(),
            status: RunStatus::QUEUED,
            sequence: 0,
        });
        self.enqueue(&mut state, &placement);
        Ok((response, stream))
    }

    fn enqueue(&self, state: &mut State, placement: &Placement) {
        let shared = &self.0;
        state.updated_at_ms = shared.runtime.now_ms();
        if !placement.busy {
            let started = match placement.queued {
                true => None,
                false => shared.promote(state),
            };
            let shared = shared.clone();
            thread::spawn(move || shared.work(started));
        }
    }
}

impl Shared {
    fn queued(&self, id: RunId, model: Model, model_id: String, prompt: String) -> Run {
        Run {
            events: RunEvents::new(self.runtime.clone(), self.id.clone(), id.clone(), model_id)
                .with_catalog(self.tools.catalog.clone())
                .with_provided(self.tools.provided.clone()),
            model,
            cancel: Cancel::new(),
            answer: None,
            settle: None,
            choice: None,
            guidance: Arc::default(),
            admitted_steers: Vec::new(),
            compaction: None,
            id,
            submit_id: EnvelopeId::default(),
            prompt,
            status: RunStatus::QUEUED,
            sequence: 0,
        }
    }

    fn admit_notice(&self, state: &mut State) {
        if state.closed || self.dropped.is_cancelled() {
            return;
        }
        let Some(notice) = self.take_notice() else {
            return;
        };
        let id: RunId = self.runtime.new_id("run").into();
        let (model, model_id) = (state.model.clone(), model_ref(&state.model));
        let mut run = self.queued(id, model, model_id, notice.text);
        run.events = run.events.with_task_trigger(notice.task_id);
        let first_waiting = state.runs.iter().position(Run::queued);
        state
            .runs
            .insert(first_waiting.unwrap_or(state.runs.len()), run);
    }

    fn take_notice(&self) -> Option<Notice> {
        self.settle_tasks();
        self.jobs.take_notice()
    }

    fn wake(self: &Arc<Self>) {
        let mut state = self.lock();
        if state.busy() {
            return;
        }
        self.admit_notice(&mut state);
        let Some(started) = self.promote(&mut state) else {
            return;
        };
        let shared = self.clone();
        thread::spawn(move || shared.work(Some(started)));
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn prompt_of(
        &self,
        request: &MessageSubmitRequest,
    ) -> Result<(String, Option<ToolChoice>), Error> {
        let offered = [
            FEATURE_DELIVERY_QUEUE,
            FEATURE_DELIVERY_STEER,
            FEATURE_TOOL_SELECTION,
            FEATURE_MODEL_SELECTION,
        ];
        refuse_unadvertised_controls(request, &offered)?;
        if request.skill_choice.is_some() {
            return Err(unadvertised(FEATURE_SKILL_SELECTION));
        }
        let steer = request.delivery == RequestedDeliveryMode::STEER;
        if steer && request.model_id.is_some() {
            return Err(Error::UnsupportedControl(Box::new(UnsupportedControl {
                feature: FEATURE_MODEL_SELECTION.into(),
                reason: CONTROL_UNSATISFIABLE,
                ..UnsupportedControl::default()
            })));
        }
        if steer && request.tool_choice.is_some() {
            return Err(unsatisfiable(String::new()));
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
        let choice = request
            .tool_choice_policy()
            .map_err(|error| unsatisfiable(error.to_string()))?;
        Ok((prompt, choice))
    }

    fn steer(
        &self,
        state: &mut State,
        prompt: String,
        submit: SubmitRequest,
    ) -> Result<(MessageSubmitResponse, EventStream), Error> {
        if state.closed {
            return Err(Error::SessionClosed);
        }
        let target = submit.request.target_run_id.unwrap_or_default();
        let index = state
            .steerable(&target)
            .map_err(|reason| Error::InvalidSteerTarget {
                run_id: target,
                reason,
                target_sequence: None,
            })?;
        let new_id = || self.runtime.new_id("message").into();
        let message_ids: Vec<MessageId> = submit
            .request
            .messages
            .into_iter()
            .map(|message| message.id.unwrap_or_else(new_id))
            .collect();
        let submission_id: SubmissionId = self.runtime.new_id("submission").into();
        let run = &mut state.runs[index];
        run.events.admit_steer(Steer {
            submission_id: submission_id.clone(),
            request_id: submit.envelope_id.clone(),
            message_ids: message_ids.clone(),
        });
        run.admitted_steers.push(submit.envelope_id);
        let guided = LoopMessage::User(UserContent::Text(prompt));
        let mut guidance = run.guidance.lock().unwrap_or_else(PoisonError::into_inner);
        guidance.push(guided);
        drop(guidance);
        let response = MessageSubmitResponse {
            session_id: self.id.clone(),
            accepted: true,
            submission_id,
            requested_delivery: RequestedDeliveryMode::STEER,
            effective_delivery: EffectiveDeliveryMode::STEER,
            admission: Admission::STEERED,
            run_id: Some(run.id.clone()),
            status: run.status.clone(),
            message_ids,
            target_sequence: Some(run.sequence),
            ..MessageSubmitResponse::default()
        };
        state.updated_at_ms = self.runtime.now_ms();
        Ok((response, closed()))
    }

    fn admission(
        &self,
        request: MessageSubmitRequest,
        run_id: RunId,
        model_id: String,
        placement: &Placement,
    ) -> MessageSubmitResponse {
        let (effective_delivery, admission, status, resolution) = placed(placement);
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
            model_id,
            message_ids: request
                .messages
                .into_iter()
                .map(|message| message.id.unwrap_or_else(new_id))
                .collect(),
            ..MessageSubmitResponse::default()
        }
    }

    fn promote(&self, state: &mut State) -> Option<Turn> {
        if state.runs.iter().any(Run::executing) {
            return None;
        }
        let index = state.runs.iter().position(Run::queued)?;
        let abandoned = self.dropped.is_cancelled();
        if !abandoned {
            self.jobs.begin_run();
            let run = &mut state.runs[index];
            let mut opening = vec![run.events.started()];
            if run.compaction.is_some() {
                opening.push(run.events.compaction_started(CompactionReason::REQUESTED));
            }
            self.publish(state, index, opening);
        }
        Some(Turn {
            index,
            cancel: state.runs[index].cancel.clone(),
            abandoned,
        })
    }

    fn work(self: &Arc<Self>, started: Option<Turn>) {
        let mut next = started.or_else(|| self.promote(&mut self.lock()));
        while let Some(turn) = next {
            let outcome = match turn.abandoned {
                true => Outcome::Abandoned,
                false => self.drive(&turn),
            };
            next = self.settle(turn, outcome);
        }
    }

    fn drive(self: &Arc<Self>, turn: &Turn) -> Outcome {
        if let Some((history, summarizer)) = self.requested(turn.index) {
            return Outcome::Compacted(match summarizer.due(&history) {
                true => summarizer.compact(&history, turn.cancel.done()),
                false => Compaction::Failed(NOTHING_TO_COMPACT.into()),
            });
        }
        let (prompts, config, choice) = self.prepare(turn.index);
        let mut replayed = match self.saved {
            Some(_) => prompts[..prompts.len() - 1].to_vec(),
            None => Vec::new(),
        };
        let mut model = config.model.clone();
        let offered = |name: &str| choice.as_ref().is_none_or(|c| c.permits(name, &[], false));
        let run = self
            .tools
            .mcp
            .start_run_offering(turn.cancel.clone(), config, prompts, offered)
            .expect("the open refused duplicate tool names");
        let mut history = Vec::new();
        let mut held = None;
        while let Some(heard) = self.hear(&run, &mut held) {
            let event = match heard {
                Heard::Loop(event) => event,
                Heard::Ask(ask) => {
                    self.request(turn.index, ask);
                    continue;
                }
            };
            remember(&mut history, &event);
            if let Event::TurnEnd(reply) = &event {
                if !reply.model.is_empty() {
                    model.id.clone_from(&reply.model);
                    model.provider.clone_from(&reply.provider);
                }
            }
            let resent = match &event {
                Event::MessageEnd { message, .. } => {
                    replayed.iter().position(|sent| sent == message)
                }
                _ => None,
            };
            match resent {
                Some(at) => drop(replayed.drain(..=at)),
                None => self.save(&model, &event, true),
            }
            if event.is_terminal() {
                return Outcome::Ended(Box::new(event), history);
            }
            let asked = asked(&event);
            if let Some(call) = asked.as_ref().filter(|call| self.provides(&call.name)) {
                let result = self.call_provided(turn.index, event, call);
                let _cancelled_meanwhile = run.resolve_tool(&call.id, result);
                continue;
            }
            self.progress(turn.index, event);
            if let Some(call) = asked {
                let result = match call.name == input::TOOL && self.asks_input {
                    true => self.ask_input(turn.index, &call),
                    false => self.run_tool(&call, &turn.cancel),
                };
                self.announce_tasks(turn.index, &call.id);
                let _cancelled_meanwhile = run.resolve_tool(&call.id, result);
            }
        }
        let stopped = Event::RunFailed(LOOP_STOPPED.into());
        self.save(&model, &stopped, true);
        Outcome::Ended(Box::new(stopped), history)
    }

    fn requested(&self, index: usize) -> Option<(Vec<LoopMessage>, Summarizer)> {
        let state = self.lock();
        let run = &state.runs[index];
        let focus = run.compaction.as_deref()?;
        let summarizer = self.summarizer_on(&state, &run.model, focus);
        Some((state.history.clone(), summarizer))
    }

    fn summarizer_on(&self, state: &State, model: &Model, focus: &str) -> Summarizer {
        let mut config = self.agent_on(model.clone());
        state.settings.apply(&mut config);
        let summarizer = summarizer(&config, None);
        summarizer.request_compaction(focus);
        summarizer
    }

    fn save(&self, model: &Model, event: &Event, in_run: bool) {
        let Some((store, recorder)) = self.saved.as_ref() else {
            return;
        };
        let queued = match saved::written(event) {
            Some(input) => {
                self.holding.store(input, Ordering::SeqCst);
                true
            }
            None => saved::recorded(event) && self.holding.swap(false, Ordering::SeqCst),
        };
        if !queued {
            return;
        }
        let (recorder, model, event) = (recorder.clone(), model.clone(), event.clone());
        let at_ms = self.runtime.now_ms();
        store.write(move || {
            let mut recorder = recorder.lock().unwrap_or_else(PoisonError::into_inner);
            let _saving_is_best_effort = recorder.record(&model, at_ms, &event, in_run);
        });
    }

    fn hear(&self, run: &LoopRun, held: &mut Option<Ask>) -> Option<Heard> {
        if held.is_none() {
            select! {
                recv(run.events()) -> event => return event.ok().map(Heard::Loop),
                recv(self.asked) -> ask => *held = ask.ok(),
            }
        }
        match run.events().try_recv() {
            Ok(event) => Some(Heard::Loop(event)),
            Err(_nothing_before_the_ask) => held.take().map(Heard::Ask),
        }
    }

    fn request(&self, index: usize, ask: Ask) {
        let mut state = self.lock();
        let run = &mut state.runs[index];
        if run.cancel.is_cancelled() {
            return;
        }
        let requested = run.events.permission_requested(&self.responder, ask.call);
        run.answer = Some(Answer::Permission(ask.answer));
        self.publish(&mut state, index, requested);
    }

    fn ask_input(&self, index: usize, call: &ToolCall) -> ToolResult {
        let Some(prompt) = input::prompt(&call.arguments) else {
            return refused(
                "the questions are not a list of text or choice questions with distinct ids",
            );
        };
        let (answer, answered) = bounded(1);
        let mut state = self.lock();
        let run = &mut state.runs[index];
        if run.cancel.is_cancelled() {
            return refused("the run was cancelled");
        }
        let requested = run.events.input_requested(&self.responder, prompt);
        run.answer = Some(Answer::Input(answer));
        self.publish(&mut state, index, requested);
        drop(state);
        match answered.recv() {
            Ok(answers) => ToolResult {
                parts: vec![LoopPart::Text(TextPart {
                    text: serde_json::to_string(&answers).unwrap_or_default(),
                })],
                ..ToolResult::default()
            },
            Err(_cancelled) => refused("the question was cancelled"),
        }
    }

    fn provides(&self, name: &str) -> bool {
        self.tools.provided().any(|tool| tool.name == name)
    }

    fn call_provided(&self, index: usize, event: Event, call: &ToolCall) -> ToolResult {
        let (settle, settled) = bounded(1);
        let mut state = self.lock();
        let run = &mut state.runs[index];
        run.settle = (!run.cancel.is_cancelled()).then_some(settle);
        let requested = run.events.project(event);
        self.publish(&mut state, index, requested);
        drop(state);
        settled.recv().unwrap_or_else(|_cancelled| {
            refused(&format!("the call to {:?} was cancelled", call.name))
        })
    }

    fn resolve_call(&self, resolution: CallResolution) -> Result<ActionCallResolveResponse, Error> {
        let mut state = self.lock();
        if state.closed {
            return Err(Error::SessionClosed);
        }
        let named = |run: &Run| run.id == resolution.request.run_id;
        let Some(index) = state.runs.iter().position(named) else {
            return Ok(unknown_call(resolution.request));
        };
        let run = &mut state.runs[index];
        let (answer, envelopes, result) = run.events.resolve_call(resolution);
        if let Some((result, settle)) = result.and_then(|result| Some((result, run.settle.take()?)))
        {
            let _loop_already_gone = settle.send(result);
        }
        self.publish(&mut state, index, envelopes);
        Ok(answer)
    }

    fn resolve(&self, resolution: InteractionResolution) -> Result<(), Error> {
        let mut state = self.lock();
        let asking = state.runs.iter().position(|run| run.answer.is_some());
        let index = asking.ok_or(Error::InteractionNotFound)?;
        let run = &mut state.runs[index];
        let resolved = match &run.answer {
            Some(Answer::Permission(answer)) => {
                let asked = run
                    .events
                    .open_request()
                    .ok_or(Error::InteractionNotFound)?;
                let choice = decide(asked, &resolution)?;
                let _loop_already_gone = answer.send(choice.1);
                run.events.permission_resolved(Some(choice))
            }
            Some(Answer::Input(answer)) => {
                let asked = run.events.open_input().ok_or(Error::InteractionNotFound)?;
                let answers = input::decide(asked, &resolution)?;
                let _loop_already_gone = answer.send(answers.clone());
                run.events.input_resolved(Some(answers))
            }
            None => return Err(Error::InteractionNotFound),
        };
        run.answer = None;
        self.publish(&mut state, index, resolved);
        Ok(())
    }

    fn progress(&self, index: usize, event: Event) {
        let mut state = self.lock();
        let envelopes = state.runs[index].events.project(event);
        self.publish(&mut state, index, envelopes);
    }

    fn settle(&self, turn: Turn, outcome: Outcome) -> Option<Turn> {
        let mut state = self.lock();
        self.end(&mut state, turn.index, outcome);
        self.admit_notice(&mut state);
        self.promote(&mut state)
    }

    fn end(&self, state: &mut State, index: usize, outcome: Outcome) {
        let run = &mut state.runs[index];
        let envelopes = match outcome {
            Outcome::Ended(event, history) => {
                state.history = history;
                match run.status == RunStatus::CANCELLING {
                    true => run.events.cancelled("cancel confirmed"),
                    false => run.events.project(uncancelled(*event)),
                }
            }
            Outcome::Compacted(compaction) => {
                let compaction = match compaction {
                    _ if run.status == RunStatus::CANCELLING => Compaction::Cancelled,
                    Compaction::Cancelled if self.dropped.is_cancelled() => {
                        Compaction::Failed(SESSION_DROPPED.into())
                    }
                    Compaction::Cancelled => Compaction::Failed(SUMMARY_ABORTED.into()),
                    compaction => compaction,
                };
                if let Compaction::Completed { history, .. } = &compaction {
                    state.history.clone_from(history);
                    let saved = Event::CompactionEnd(compaction.clone());
                    self.save(&run.model, &saved, false);
                }
                run.events.compacted(compaction)
            }
            Outcome::Abandoned => run.events.project(Event::RunFailed(SESSION_DROPPED.into())),
            Outcome::Withdrawn => run.events.cancelled("cancelled before promotion"),
        };
        self.publish(state, index, envelopes);
    }

    fn cancel(&self, run_id: RunId) -> Result<RunCancelResponse, Error> {
        let mut state = self.lock();
        let (index, cancellation) = state.cancellation(&run_id)?;
        let status = match cancellation {
            Cancellation::Underway(status) => status,
            Cancellation::Withdraw => {
                self.end(&mut state, index, Outcome::Withdrawn);
                RunStatus::CANCELLING
            }
            Cancellation::Stop => {
                self.stop(&mut state, index);
                RunStatus::CANCELLING
            }
        };
        Ok(RunCancelResponse {
            session_id: self.id.clone(),
            run_id,
            accepted: true,
            status,
        })
    }

    fn stop(&self, state: &mut State, index: usize) {
        let run = &mut state.runs[index];
        run.status = RunStatus::CANCELLING;
        run.stop();
        self.jobs.end_moved();
        let envelopes = run.events.cancelling();
        self.publish(state, index, envelopes);
    }

    fn prepare(self: &Arc<Self>, index: usize) -> (Vec<LoopMessage>, Config, Option<ToolChoice>) {
        let mut state = self.lock();
        let prompt = std::mem::take(&mut state.runs[index].prompt);
        let mut prompts = state.history.clone();
        prompts.push(LoopMessage::User(UserContent::Text(prompt)));
        let run = &state.runs[index];
        let choice = run.choice.clone();
        let mut config = self.agent_on(run.model.clone());
        state.settings.apply(&mut config);
        if let Some(policy) = &state.settings.policy {
            config.compactor = match state.settings.compact_at(policy, &run.model) {
                Ok(at) => at.map(|at| Arc::new(summarizer(&config, Some(at))) as _),
                Err(_unmeasurable_on_this_model_leaves_the_run_uncompacted) => None,
            };
        }
        let shared = Arc::downgrade(self);
        config.notice = Some(Arc::new(move || {
            let notice = shared.upgrade()?.take_notice()?;
            Some(LoopMessage::User(UserContent::Text(notice.text)))
        }));
        let host = config.steering_messages.take();
        config.steering_messages = Some(run.events.steering(host, run.guidance.clone()));
        if let Some(choice) = choice.clone() {
            config
                .tools
                .retain(|tool| choice.permits(&tool.name, &[], false));
            config.gate = Some(Arc::new(Chosen {
                choice: choice.clone(),
                gate: config.gate.take(),
            }));
        }
        (prompts, config, choice)
    }

    fn agent_on(&self, model: Model) -> Config {
        let own_provider = model.provider == self.own_provider;
        Config {
            api_key: self.agent.api_key.clone().filter(|_| own_provider),
            model,
            ..self.agent.clone()
        }
    }

    fn run_tool(&self, call: &ToolCall, cancel: &Cancel) -> ToolResult {
        let execute = || {
            let store = self.store.as_deref();
            execute_job(&self.jobs, call, store, &|| cancel.is_cancelled())
                .unwrap_or_else(|| (self.execute)(call, cancel))
        };
        catch_unwind(AssertUnwindSafe(execute)).unwrap_or_else(|_| ToolResult {
            parts: vec![LoopPart::Text(TextPart {
                text: format!("the tool {:?} panicked", call.name),
            })],
            is_error: true,
            ..ToolResult::default()
        })
    }

    fn announce_tasks(&self, index: usize, call_id: &str) {
        let run_id = self.lock().runs[index].id.clone();
        let mut origins = self.origins.lock().unwrap_or_else(PoisonError::into_inner);
        for task in self.jobs.tasks_for_call(Some(call_id)) {
            if origins.iter().any(|origin| origin.task_id == task.task_id) {
                continue;
            }
            let row = started_row(&task, run_id.clone());
            self.emit(
                EnvelopeType::SESSION_TASK_STARTED,
                &SessionTaskStarted { task: row },
            );
            origins.push(Origin {
                task_id: task.task_id,
                run_id: run_id.clone(),
                ended: false,
            });
        }
        drop(origins);
        self.settle_tasks();
    }

    fn settle_tasks(&self) {
        let mut origins = self.origins.lock().unwrap_or_else(PoisonError::into_inner);
        for task in self.jobs.tasks() {
            let Some(origin) = origins
                .iter_mut()
                .find(|origin| origin.task_id == task.task_id)
            else {
                continue;
            };
            if origin.ended || task.status == Status::Running {
                continue;
            }
            origin.ended = true;
            let row = task_row(&task, None);
            let ended = SessionTaskEnded {
                task_id: row.task_id,
                status: row.status,
                cause: row.cause,
            };
            self.emit(EnvelopeType::SESSION_TASK_ENDED, &ended);
        }
    }

    fn emit(&self, kind: EnvelopeType, payload: &impl serde::Serialize) {
        let Some(events) = self
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        else {
            return;
        };
        let envelope = Envelope {
            session_id: Some(self.id.clone()),
            timestamp_ms: Some(self.runtime.now_ms()),
            capability_revision: Some(CAPABILITY_REVISION.into()),
            ..Envelope::new(kind, self.runtime.new_id("event"), payload)
                .expect("a task event serializes")
        };
        events(envelope);
    }

    fn task_rows(&self) -> (Vec<SessionTask>, bool) {
        let origins = self.origins.lock().unwrap_or_else(PoisonError::into_inner);
        let mut tasks = self.jobs.tasks();
        tasks.sort_by_key(|task| (task.status == Status::Running, task.ended_order));
        let ended = tasks
            .iter()
            .filter(|task| task.status != Status::Running)
            .count();
        let dropped = ended.saturating_sub(ENDED_TASK_CAPACITY);
        let rows = tasks.iter().skip(dropped).map(|task| {
            let origin = origins.iter().find(|origin| origin.task_id == task.task_id);
            task_row(task, origin.map(|origin| origin.run_id.clone()))
        });
        (rows.collect(), dropped > 0)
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

    fn transcript_cursor(&self) -> String {
        let Some((store, recorder)) = &self.saved else {
            return String::new();
        };
        store.flush();
        let mut recorder = recorder.lock().unwrap_or_else(PoisonError::into_inner);
        recorder.transcript_cursor().unwrap_or_default()
    }

    fn snapshot(&self, state: &State, transcript_cursor: String) -> SessionState {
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
        let (tasks, tasks_truncated) = self.task_rows();
        SessionState {
            session_id: self.id.clone(),
            tasks,
            tasks_truncated,
            status: match (state.closed, running) {
                (true, _) => SessionStatus::CLOSED,
                (_, Some(run)) if !run.events.pending_interactions().is_empty() => {
                    SessionStatus::WAITING_FOR_INPUT
                }
                (_, Some(_)) => SessionStatus::RUNNING,
                _ if state.busy() => SessionStatus::QUEUED,
                _ => SessionStatus::IDLE,
            },
            active_run_id: running.map(|run| run.id.clone()),
            active_runs: live().zip(first_place..).map(active_run).collect(),
            current_model_id: model_ref(&state.model),
            transcript_cursor,
            reasoning_level: state.settings.reasoning.clone(),
            compaction_policy: state.settings.policy.clone(),
            updated_at_ms: state.updated_at_ms,
            sources: self.tools.sources.clone(),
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
            recovery: state.recovered.then(|| RecoveryMetadata {
                recovered: true,
                ..RecoveryMetadata::default()
            }),
            ..SessionState::default()
        }
    }

    fn replay(&self, request: ResumeRequest) -> Result<(Recovery, EventStream), Error> {
        let cursor = self.transcript_cursor();
        let state = self.lock();
        let run = state.replayable(&request)?;
        let (recovery, stream) = self.journal.resume(
            self.snapshot(&state, cursor),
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
        drop(state);
        self.tools.mcp.close();
        self.jobs.end_all();
        if let Some((store, _)) = &self.saved {
            store.flush();
        }
        Ok(())
    }

    fn task_output(&self, task_id: &str, from: u64) -> Result<SessionTaskOutputResponse, Error> {
        let output = self.jobs.output_task(task_id, from).map_err(task_error)?;
        Ok(SessionTaskOutputResponse {
            output: output.text,
            next: output.next,
            truncated: false,
            ended: output.ended,
        })
    }

    fn cancel_task(&self, task_id: &str) -> Result<SessionTaskCancelResponse, Error> {
        let requested = self.jobs.cancel_task(task_id).map_err(task_error)?;
        let outcome = if requested {
            "requested"
        } else {
            "already_ended"
        };
        Ok(SessionTaskCancelResponse {
            outcome: outcome.into(),
        })
    }

    fn switch_model(
        &self,
        request: SessionModelSwitchRequest,
    ) -> Result<(SessionModelSwitchResponse, SessionState), Error> {
        let cursor = self.transcript_cursor();
        let mut state = self.lock();
        if state.closed {
            return Err(Error::SessionClosed);
        }
        if request.session_id != self.id {
            return Err(Error::InvalidSubmission);
        }
        if state.busy() {
            return Err(Error::RunActive);
        }
        let model = listed(&self.models, &request.model_id)?;
        let previous = std::mem::replace(&mut state.model, model);
        state.updated_at_ms = self.runtime.now_ms();
        let response = SessionModelSwitchResponse {
            session_id: self.id.clone(),
            model_id: request.model_id,
            previous_model_id: model_ref(&previous),
        };
        Ok((response, self.snapshot(&state, cursor)))
    }

    fn update_settings(
        &self,
        request: SessionSettingsUpdateRequest,
    ) -> Result<(SessionSettingsUpdateResponse, SessionState), Error> {
        let advertised = descriptor(self.saved.is_some()).capabilities;
        refuse_unadvertised_live_settings(&request, &advertised)?;
        let asked = request.reasoning_level;
        let reasoning = (!asked.is_empty()).then(|| level(&asked)).transpose()?;
        if reasoning.is_none() && request.compaction_policy.is_none() {
            return Err(Error::InvalidSubmission);
        }
        let cursor = self.transcript_cursor();
        let mut state = self.lock();
        if state.closed {
            return Err(Error::SessionClosed);
        }
        if request.session_id != self.id {
            return Err(Error::InvalidSubmission);
        }
        if state.busy() {
            return Err(Error::RunActive);
        }
        let level = reasoning
            .clone()
            .unwrap_or(state.settings.reasoning.clone());
        let mut updated = state
            .settings
            .live(level, &state.model, &request.extensions)?;
        if let Some(policy) = &request.compaction_policy {
            updated.compact_at(policy, &state.model)?;
            updated.policy = Some(policy.clone());
        }
        let previous = std::mem::replace(&mut state.settings, updated);
        state.updated_at_ms = self.runtime.now_ms();
        let mut response = SessionSettingsUpdateResponse {
            session_id: self.id.clone(),
            ..SessionSettingsUpdateResponse::default()
        };
        if let Some(reasoning) = reasoning {
            response.reasoning_level = reasoning;
            response.previous_reasoning_level = previous.reasoning;
        }
        if let Some(policy) = request.compaction_policy {
            response.compaction_policy = Some(policy);
            response.previous_compaction_policy = previous.policy;
        }
        Ok((response, self.snapshot(&state, cursor)))
    }

    fn list_models(&self, request: ModelsRequest) -> Result<Catalog, Error> {
        let current = {
            let state = self.lock();
            if state.closed {
                return Err(Error::SessionClosed);
            }
            model_ref(&state.model)
        };
        if !request.session_id.as_str().is_empty() && request.session_id != self.id {
            return Err(Error::InvalidSubmission);
        }
        if !request.allows_degraded(FEATURE_MODELS_LIST) {
            return Err(Error::DegradedControl(FEATURE_MODELS_LIST.into()));
        }
        let listed = self.models.iter().filter_map(|model| {
            let id = model_ref(model);
            (!id.is_empty()).then(|| ModelDescriptor {
                default: id == current,
                id,
                display_name: model.name.clone(),
                provider_id: model.provider.clone(),
                context_window: model.context_window.into(),
                ..ModelDescriptor::default()
            })
        });
        Ok(Catalog {
            revision: CAPABILITY_REVISION.into(),
            models: ModelsResponse {
                session_id: self.id.clone(),
                current_model_id: current.clone(),
                models: listed.collect(),
                ..ModelsResponse::default()
            },
        })
    }

    fn list_tools(&self, request: ToolsListRequest) -> Result<ToolCatalog, Error> {
        if self.lock().closed {
            return Err(Error::SessionClosed);
        }
        let named = request.session_id.as_ref();
        if named.is_some_and(|id| !id.as_str().is_empty() && *id != self.id) {
            return Err(Error::RunNotFound);
        }
        Ok(ToolCatalog {
            revision: CAPABILITY_REVISION.into(),
            tools: ToolsListResponse {
                session_id: request.session_id,
                sources: self.tools.sources.clone(),
                tools: self.tools.catalog.to_vec(),
            },
        })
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
        Box::pin(async {
            let cursor = self.0.transcript_cursor();
            Ok(self.0.snapshot(&self.0.lock(), cursor))
        })
    }

    fn resolve(&self, resolution: InteractionResolution) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.0.resolve(resolution) })
    }

    fn cancel(&self, run_id: RunId) -> BoxFuture<'_, RunCancelResponse> {
        Box::pin(async move { self.0.cancel(run_id) })
    }

    fn resume(&self, request: ResumeRequest) -> BoxFuture<'_, (Recovery, EventStream)> {
        Box::pin(async move { self.0.replay(request) })
    }

    fn native_session_id(&self) -> Option<String> {
        self.0.saved.as_ref().map(|_| self.0.id.as_str().to_owned())
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async { self.0.close() })
    }

    fn call_resolver(&self) -> Option<&dyn CallResolver> {
        Some(self)
    }

    fn tool_lister(&self) -> Option<&dyn ToolLister> {
        Some(self)
    }

    fn model_lister(&self) -> Option<&dyn ModelLister> {
        Some(self)
    }

    fn model_switcher(&self) -> Option<&dyn ModelSwitcher> {
        Some(self)
    }

    fn settings_updater(&self) -> Option<&dyn SettingsUpdater> {
        Some(self)
    }

    fn compactor(&self) -> Option<&dyn oxap_adapter::Compactor> {
        Some(self)
    }

    fn task_output_reader(&self) -> Option<&dyn TaskOutputReader> {
        Some(self)
    }

    fn task_canceller(&self) -> Option<&dyn TaskCanceller> {
        Some(self)
    }

    fn publish_session_events(&self, events: SessionEvents) {
        *self.0.events.lock().unwrap_or_else(PoisonError::into_inner) = Some(events);
    }
}

impl oxap_adapter::Compactor for Session {
    fn compact(
        &self,
        request: CompactRequest,
    ) -> BoxFuture<'_, (SessionCompactResponse, EventStream)> {
        Box::pin(async move { Session::compact(self, request) })
    }
}

impl TaskOutputReader for Session {
    fn task_output(
        &self,
        task_id: String,
        from: Option<u64>,
    ) -> BoxFuture<'_, SessionTaskOutputResponse> {
        Box::pin(async move { self.0.task_output(&task_id, from.unwrap_or(0)) })
    }
}

impl TaskCanceller for Session {
    fn cancel_task(&self, task_id: String) -> BoxFuture<'_, SessionTaskCancelResponse> {
        Box::pin(async move { self.0.cancel_task(&task_id) })
    }
}

impl SettingsUpdater for Session {
    fn update_settings(
        &self,
        request: SessionSettingsUpdateRequest,
    ) -> BoxFuture<'_, (SessionSettingsUpdateResponse, SessionState)> {
        Box::pin(async move { self.0.update_settings(request) })
    }
}

impl ModelSwitcher for Session {
    fn switch_model(
        &self,
        request: SessionModelSwitchRequest,
    ) -> BoxFuture<'_, (SessionModelSwitchResponse, SessionState)> {
        Box::pin(async move { self.0.switch_model(request) })
    }
}

impl ModelLister for Session {
    fn models(&self, request: ModelsRequest) -> BoxFuture<'_, Catalog> {
        Box::pin(async move { self.0.list_models(request) })
    }
}

impl CallResolver for Session {
    fn resolve_call(&self, resolution: CallResolution) -> BoxFuture<'_, ActionCallResolveResponse> {
        let resolved = self.0.resolve_call(resolution);
        Box::pin(async move { resolved })
    }
}

impl ToolLister for Session {
    fn tools(&self, request: ToolsListRequest) -> BoxFuture<'_, ToolCatalog> {
        Box::pin(async move { self.0.list_tools(request) })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.0.dropped.cancel();
        let mut state = self.0.lock();
        let closed = state.closed;
        state.runs.iter_mut().for_each(Run::stop);
        drop(state);
        self.0.tools.mcp.close();
        self.0.jobs.end_all();
        if let Some((store, _)) = self.0.saved.as_ref().filter(|_| !closed) {
            store.flush();
        }
    }
}

struct Chosen {
    choice: ToolChoice,
    gate: Option<Arc<dyn Gate>>,
}

impl Gate for Chosen {
    fn approves(&self, call: &ToolCall) -> bool {
        let gate = self.gate.as_ref();
        self.choice.permits(&call.name, &[], false) && gate.is_none_or(|gate| gate.approves(call))
    }

    fn approves_operation(&self, call: &ToolCall, operation: Operation) -> bool {
        let gate = self.gate.as_ref();
        self.choice.permits(&call.name, &[], false)
            && gate.is_some_and(|gate| gate.approves_operation(call, operation))
    }
}

fn refused(text: &str) -> ToolResult {
    ToolResult {
        parts: vec![LoopPart::Text(TextPart { text: text.into() })],
        is_error: true,
        ..ToolResult::default()
    }
}

fn summarizer(config: &Config, compact_at: Option<u64>) -> Summarizer {
    Summarizer {
        model: config.model.clone(),
        streamer: config.streamer.clone(),
        options: config.options.clone(),
        system_prompt: config.system_prompt.clone(),
        api_key: config.api_key.clone(),
        get_api_key: config.get_api_key.clone(),
        session_id: config.session_id.clone(),
        thinking_budgets: config.thinking_budgets,
        compact_at,
        first_byte_timeout: config.first_byte_timeout,
        idle_timeout: config.idle_timeout,
        transcript_dir: None,
        transcripts: Mutex::default(),
        focus: Mutex::default(),
    }
}

fn placed(placement: &Placement) -> (EffectiveDeliveryMode, Admission, RunStatus, &'static str) {
    let resolution = match placement.busy {
        true => "session_busy",
        false => "session_idle",
    };
    match placement.queued {
        true => (
            EffectiveDeliveryMode::QUEUE,
            Admission::QUEUED,
            RunStatus::QUEUED,
            resolution,
        ),
        false => (
            EffectiveDeliveryMode::START,
            Admission::STARTED,
            RunStatus::RUNNING,
            resolution,
        ),
    }
}

pub(crate) fn started_row(task: &Task, run_id: RunId) -> SessionTask {
    SessionTask {
        status: "running".into(),
        cause: String::new(),
        ..task_row(task, Some(run_id))
    }
}

fn task_row(task: &Task, run_id: Option<RunId>) -> SessionTask {
    let status = match task.status {
        Status::Running => "running",
        Status::Completed => "completed",
        Status::Failed => "failed",
        Status::Cancelled => "cancelled",
    };
    let cause = task.cause.map(|cause| match cause {
        Cause::Finished => "finished",
        Cause::Expired => "expired",
        Cause::CancelledByHost => "cancelled_by_host",
        Cause::CancelledByModel => "cancelled_by_model",
        Cause::SessionClosed => "session_closed",
    });
    SessionTask {
        task_id: task.task_id.clone(),
        kind: "command".into(),
        status: status.into(),
        run_id,
        tool_call_id: task.tool_call_id.clone(),
        cause: cause.unwrap_or_default().into(),
        cancellable: true,
    }
}

fn task_error(error: JobError) -> Error {
    match error {
        JobError::UnknownJob => Error::InvalidSubmission,
        JobError::InvalidOffset => Error::InvalidRequest,
        _ => Error::harness("the task output could not be read"),
    }
}

fn unknown_call(request: ActionCallResolveRequest) -> ActionCallResolveResponse {
    ActionCallResolveResponse {
        interaction_id: request.interaction_id,
        session_id: request.session_id,
        run_id: request.run_id,
        tool_call_id: request.tool_call_id,
        reason: ResolveReason::UNKNOWN_INTERACTION,
        ..ActionCallResolveResponse::default()
    }
}

fn unsatisfiable(detail: String) -> Error {
    Error::UnsupportedControl(Box::new(UnsupportedControl {
        feature: FEATURE_TOOL_SELECTION.into(),
        reason: CONTROL_UNSATISFIABLE,
        detail,
        ..UnsupportedControl::default()
    }))
}

fn status_after(kind: &EnvelopeType) -> Option<RunStatus> {
    let statuses = [
        (EnvelopeType::RUN_STARTED, RunStatus::RUNNING),
        (
            EnvelopeType::ACTION_PERMISSION_REQUESTED,
            RunStatus::WAITING_FOR_INPUT,
        ),
        (EnvelopeType::ACTION_PERMISSION_RESOLVED, RunStatus::RUNNING),
        (
            EnvelopeType::USER_INPUT_REQUESTED,
            RunStatus::WAITING_FOR_INPUT,
        ),
        (EnvelopeType::USER_INPUT_RESOLVED, RunStatus::RUNNING),
        (EnvelopeType::RUN_COMPLETED, RunStatus::COMPLETED),
        (EnvelopeType::RUN_FAILED, RunStatus::FAILED),
        (EnvelopeType::RUN_CANCELLED, RunStatus::CANCELLED),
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
        Event::AgentEnd(result) => history.clone_from(&result.messages),
        _ => {}
    }
    if let Some(LoopMessage::Assistant(reply)) = history.last().filter(|_| event.is_terminal()) {
        if not_kept(reply) {
            history.pop();
            while matches!(history.last(), Some(LoopMessage::User(_))) {
                history.pop();
            }
        }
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
        admitted_submit_requests: submit_of(run)
            .into_iter()
            .chain(run.admitted_steers.iter().cloned())
            .collect(),
        pending_steers: run.events.pending_steers(),
        pending_interactions: run.events.pending_interactions(),
        acknowledged_interactions: run.events.acknowledged_interactions(),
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

pub fn model_ref(model: &Model) -> String {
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

fn listed(models: &[Model], wanted: &str) -> Result<Model, Error> {
    let found = models.iter().find(|model| model_ref(model) == wanted);
    found
        .cloned()
        .ok_or_else(|| Error::ModelNotFound(wanted.into()))
}
