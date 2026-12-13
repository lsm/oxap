use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use crossbeam_channel::{Receiver, Sender};

use oxap_adapter::journal::Journal;
use oxap_adapter::runtime::Runtime;
use oxap_adapter::{
    refuse_unadvertised_controls, Error, EventStream, InteractionResolution, Recovery,
    ResumeRequest, UnsupportedControl, CONTROL_UNSATISFIABLE,
};
use oxap_protocol::{
    Admission, EffectiveDeliveryMode, InputQuestion, InteractionId, MessageId, MessageRole,
    MessageSubmitRequest, MessageSubmitResponse, ParticipantId, RequestedDeliveryMode,
    RunCancelResponse, RunId, RunStatus, SessionSettingsUpdateRequest,
    SessionSettingsUpdateResponse, SessionState, SessionStatus, SubmissionId, ToolCallId, Usage,
    FEATURE_MODEL_SELECTION, FEATURE_SKILL_SELECTION, FEATURE_STRUCTURED_OUTPUT,
    FEATURE_TOOL_SELECTION,
};
use oxap_validation::OutputSchema;
use serde_json::value::RawValue;

use crate::adapter::{call, decode_reply, native_protocol};
use crate::caller::Caller;
use crate::client::Client;
use crate::images::{append_content, unsupported_image, ImageModels, MAX_IMAGE_TURN_FRAME};
use crate::native::{TokenUsageBreakdown, TurnStartParams, TurnStartResponse, METHOD_TURN_START};
use crate::rpc::{Inbound, IncomingRequest, Message, DIALECT};
use crate::selection::Selection;

#[derive(Default)]
pub(crate) struct Run {
    pub(crate) manual: bool,
    pub(crate) compaction: Option<(oxap_protocol::CompactionId, String)>,
    pub(crate) overflow: bool,
    pub(crate) model: String,
    pub(crate) blocked_skills: Vec<String>,
    pub(crate) message_id: MessageId,
    pub(crate) started: bool,
    pub(crate) terminal: bool,
    pub(crate) next: u64,
    pub(crate) text: String,
    pub(crate) schema: Option<OutputSchema>,
    pub(crate) final_text: Option<String>,
    pub(crate) turn: String,
    pub(crate) settled: Option<RunStatus>,
    pub(crate) cancel_pending: bool,
    pub(crate) flight: Option<Receiver<()>>,
    pub(crate) base: TokenUsageBreakdown,
    pub(crate) usage: Option<Usage>,
}

#[derive(Clone)]
pub(crate) struct Binding {
    pub(crate) run: RunId,
    pub(crate) tool_call: ToolCallId,
    pub(crate) name: String,
    pub(crate) source: String,
    pub(crate) arguments: Box<RawValue>,
    pub(crate) native_item: Option<Box<RawValue>>,
    pub(crate) terminal: bool,
    pub(crate) order: u64,
}

#[derive(Clone)]
pub(crate) struct Interaction {
    pub(crate) run: RunId,
    pub(crate) tool_call: ToolCallId,
    pub(crate) request: Arc<IncomingRequest>,
    pub(crate) resolved: bool,
    pub(crate) choices: Vec<String>,
    pub(crate) elicitation: bool,
    pub(crate) questions: Option<Vec<InputQuestion>>,
    pub(crate) order: u64,
}

pub(crate) struct Inner {
    pub(crate) state: SessionState,
    pub(crate) closed: bool,
    pub(crate) active: Option<RunId>,
    pub(crate) runs: HashMap<RunId, Run>,
    pub(crate) turns: HashMap<String, RunId>,
    pub(crate) items: HashMap<String, Binding>,
    pub(crate) served_tools: Option<HashMap<String, String>>,
    pub(crate) interactions: HashMap<InteractionId, Interaction>,
    pub(crate) next_order: u64,
    pub(crate) thread_usage: TokenUsageBreakdown,
    pub(crate) effort: String,
    pub(crate) completed_turn: bool,
}

fn compact_run(
    inner: &Inner,
    request: &oxap_protocol::SessionCompactRequest,
) -> Result<Run, Error> {
    use oxap_protocol::FEATURE_SESSION_COMPACT;
    if request.session_id != inner.state.session_id {
        return Err(Error::InvalidSubmission);
    }
    if !request.delivery.is_empty() && request.delivery != RequestedDeliveryMode::AUTO {
        return Err(Error::UnsupportedControl(Box::new(
            UnsupportedControl::unadvertised(&format!(
                "session.message.delivery.{}",
                request.delivery.as_str()
            )),
        )));
    }
    if request.focus.is_some() && !request.allows_degraded(FEATURE_SESSION_COMPACT) {
        return Err(Error::DegradedControl(FEATURE_SESSION_COMPACT.into()));
    }
    if inner.closed {
        return Err(Error::SessionClosed);
    }
    if inner.active.is_some() {
        return Err(Error::RunActive);
    }
    if request.continue_after {
        return Err(Error::UnsupportedControl(Box::new(UnsupportedControl {
            feature: FEATURE_SESSION_COMPACT.into(),
            reason: CONTROL_UNSATISFIABLE,
            field: "continue".into(),
            ..UnsupportedControl::default()
        })));
    }
    Ok(Run {
        manual: true,
        model: inner.state.current_model_id.clone(),
        ..Run::default()
    })
}

pub(crate) struct TurnRoute {
    pub(crate) model: String,
    pub(crate) skill_directory: String,
    pub(crate) images: Arc<ImageModels>,
    pub(crate) revision: String,
    pub(crate) frame_limit: usize,
    pub(crate) selection: Mutex<Selection>,
}

pub(crate) struct Shared {
    pub(crate) client: Arc<dyn Client>,
    pub(crate) thread_id: String,
    pub(crate) participant: ParticipantId,
    pub(crate) route: TurnRoute,
    pub(crate) runtime: Runtime,
    pub(crate) journal: Journal,
    pub(crate) operating: Mutex<Operating>,
    pub(crate) listing: Mutex<()>,
    idle: Condvar,
    pub(crate) thread_closed: Mutex<Option<Sender<()>>>,
    inner: Mutex<Inner>,
    stop: Mutex<Option<Sender<()>>>,
    pub(crate) stopped: Receiver<()>,
}

#[derive(Default)]
pub(crate) struct Operating {
    pub(crate) starting: bool,
    pub(crate) compact_turn: Option<Sender<String>>,
    pub(crate) deferred: Vec<Inbound>,
}

pub struct Session {
    pub(crate) shared: Arc<Shared>,
}

pub(crate) fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

struct Starting<'a>(&'a Shared);

impl Drop for Starting<'_> {
    fn drop(&mut self) {
        let mut operating = hold(&self.0.operating);
        {
            let mut inner = self.0.lock();
            inner.active = None;
            inner.closed = true;
            inner.state.active_run_id = None;
            inner.state.status = SessionStatus::CLOSED;
        }
        operating.deferred.clear();
        operating.starting = false;
        self.0.idle.notify_all();
    }
}

impl Shared {
    pub(crate) fn new(
        client: Arc<dyn Client>,
        thread_id: String,
        participant: ParticipantId,
        route: TurnRoute,
        runtime: Runtime,
        capacity: usize,
        state: SessionState,
    ) -> Self {
        let (stop, stopped) = crossbeam_channel::bounded(0);
        let completed_turn = hold(&route.selection).completed_turn;
        Self {
            client,
            thread_closed: Mutex::default(),
            thread_id,
            participant,
            route,
            runtime,
            journal: Journal::new(capacity),
            operating: Mutex::default(),
            listing: Mutex::default(),
            idle: Condvar::new(),
            inner: Mutex::new(Inner {
                state,
                closed: false,
                active: None,
                runs: HashMap::new(),
                turns: HashMap::new(),
                items: HashMap::new(),
                served_tools: None,
                interactions: HashMap::new(),
                next_order: 0,
                thread_usage: TokenUsageBreakdown::default(),
                effort: String::new(),
                completed_turn,
            }),
            stop: Mutex::new(Some(stop)),
            stopped,
        }
    }

    pub(crate) fn operate(&self) -> MutexGuard<'_, Operating> {
        let mut operating = hold(&self.operating);
        while operating.starting {
            operating = self
                .idle
                .wait(operating)
                .unwrap_or_else(|poison| poison.into_inner());
        }
        operating
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Inner> {
        hold(&self.inner)
    }

    pub fn native_session_id(&self) -> String {
        self.thread_id.clone()
    }

    pub(crate) fn submit(
        &self,
        request: MessageSubmitRequest,
        caller: &Caller,
    ) -> Result<(MessageSubmitResponse, EventStream), Error> {
        let mut operating = self.operate();
        caller.here()?;
        refuse_unadvertised_controls(
            &request,
            &[
                FEATURE_MODEL_SELECTION,
                FEATURE_STRUCTURED_OUTPUT,
                FEATURE_TOOL_SELECTION,
                FEATURE_SKILL_SELECTION,
            ],
        )?;
        let mut model = match &request.model_id {
            Some(model) if model.is_empty() => return Err(Error::ModelNotFound(String::new())),
            Some(model) => model.clone(),
            None => self.route.model.clone(),
        };
        let schema = match &request.output_schema {
            Some(schema) => Some(OutputSchema::compile(schema.get()).map_err(|detail| {
                Error::UnsupportedControl(Box::new(UnsupportedControl {
                    feature: FEATURE_STRUCTURED_OUTPUT.into(),
                    reason: CONTROL_UNSATISFIABLE,
                    field: "output_schema".into(),
                    detail,
                    ..UnsupportedControl::default()
                }))
            })?),
            None => None,
        };
        let session_id = self.lock().state.session_id.clone();
        if request.session_id != session_id
            || request.messages.is_empty()
            || !(request.delivery.is_empty() || request.delivery == RequestedDeliveryMode::AUTO)
            || request
                .allow_degraded_features
                .iter()
                .any(|key| key != FEATURE_TOOL_SELECTION && key != FEATURE_SKILL_SELECTION)
            || !request.metadata.is_empty()
        {
            return Err(Error::InvalidSubmission);
        }
        let mut input = Vec::with_capacity(request.messages.len());
        let mut encoded = 0;
        for message in &request.messages {
            if message.role != MessageRole::USER {
                return Err(Error::UnsupportedInput);
            }
            append_content(&mut input, &message.content, &mut encoded)?;
        }
        if encoded > 0 {
            if model.is_empty() {
                model = self.lock().state.current_model_id.clone();
                if model.is_empty() {
                    model.clone_from(&self.route.images.default_model);
                }
            }
            if !self.route.images.supports(&model) {
                return Err(unsupported_image());
            }
        }
        {
            let inner = self.lock();
            if inner.closed {
                return Err(Error::SessionClosed);
            }
            if inner.active.is_some() {
                return Err(Error::RunActive);
            }
        }
        let params = TurnStartParams {
            thread_id: self.thread_id.clone(),
            input,
            model: model.clone(),
            effort: self.lock().effort.clone(),
            output_schema: request.output_schema.clone(),
        };
        let prepared = if encoded > 0 {
            let params = serde_json::value::to_raw_value(&params).map_err(Error::harness)?;
            let id = self.client.reserve_request_id();
            let frame = Message::request(id.clone(), METHOD_TURN_START, Some(params.clone()))
                .encode(&DIALECT)
                .map_err(Error::harness)?;
            if frame.len() > self.route.frame_limit.min(MAX_IMAGE_TURN_FRAME) {
                return Err(Error::InvalidSubmissionDetail(
                    "the Codex turn exceeds the native frame limit",
                ));
            }
            Some((id, params))
        } else {
            None
        };
        if self.needs_run_policy(&request) {
            operating.starting = true;
            drop(operating);
            let outcome = self.apply_run_policy(&request, caller);
            operating = hold(&self.operating);
            self.finish_start(&mut operating);
            outcome?;
        }
        let message_ids = request
            .messages
            .iter()
            .map(|message| match &message.id {
                Some(id) if !id.as_str().is_empty() => id.clone(),
                _ => MessageId::from(self.runtime.new_id("message")),
            })
            .collect();
        let blocked_skills = hold(&self.route.selection).skills.clone();
        let run = Run {
            model: model.clone(),
            blocked_skills,
            schema,
            ..Run::default()
        };
        let (run_id, submission_id, stream) = self.start_run(operating, run, || {
            caller
                .call(&self.client, || match prepared {
                    Some((id, raw)) => {
                        let result = self.client.call_reserved(id, METHOD_TURN_START, raw)?;
                        decode_reply::<TurnStartResponse>(METHOD_TURN_START, &result)
                    }
                    None => call::<TurnStartResponse>(&*self.client, METHOD_TURN_START, &params),
                })
                .map(|response| response.turn.id)
        })?;
        Ok((
            MessageSubmitResponse {
                session_id,
                accepted: true,
                submission_id,
                requested_delivery: RequestedDeliveryMode::AUTO,
                effective_delivery: EffectiveDeliveryMode::START,
                delivery_resolution: "session_idle".into(),
                admission: Admission::STARTED,
                run_id: Some(run_id),
                status: RunStatus::RUNNING,
                model_id: model,
                message_ids,
                ..MessageSubmitResponse::default()
            },
            stream,
        ))
    }

    pub(crate) fn compact(
        &self,
        request: oxap_protocol::SessionCompactRequest,
        caller: &Caller,
    ) -> Result<(oxap_protocol::SessionCompactResponse, EventStream), Error> {
        use crate::native::{CompactParams, CompactResponse, METHOD_COMPACT};
        let mut operating = self.operate();
        caller.here()?;
        let run = compact_run(&self.lock(), &request)?;
        let (send, turn) = crossbeam_channel::bounded(1);
        operating.compact_turn = Some(send);
        let (id, submission_id, stream) = self.start_run(operating, run, || {
            caller.call(&self.client, || {
                call::<CompactResponse>(
                    &*self.client,
                    METHOD_COMPACT,
                    &CompactParams {
                        thread_id: &self.thread_id,
                    },
                )?;
                Ok(crossbeam_channel::select! {
                    recv(turn) -> id => id.unwrap_or_default(),
                    recv(self.client.done()) -> _ => String::new(),
                    recv(caller.cancelled()) -> _ => String::new(),
                    default(std::time::Duration::from_secs(60)) => {
                        return Err(crate::rpc::error(crate::rpc::Fault::DeadlineExceeded));
                    }
                })
            })
        })?;
        Ok((
            oxap_protocol::SessionCompactResponse {
                session_id: request.session_id,
                accepted: true,
                submission_id,
                requested_delivery: RequestedDeliveryMode::AUTO,
                effective_delivery: EffectiveDeliveryMode::START,
                delivery_resolution: "session_idle".into(),
                admission: Admission::STARTED,
                run_id: Some(id),
                status: RunStatus::RUNNING,
            },
            stream,
        ))
    }

    fn start_run(
        &self,
        mut operating: MutexGuard<'_, Operating>,
        mut run: Run,
        start: impl FnOnce() -> Result<String, crate::rpc::Error>,
    ) -> Result<(RunId, SubmissionId, EventStream), Error> {
        let run_id = RunId::from(self.runtime.new_id("run"));
        run.message_id = MessageId::from(self.runtime.new_id("message"));
        {
            let mut inner = self.lock();
            run.base = inner.thread_usage;
            run.next = 1;
            inner.active = Some(run_id.clone());
            inner.state.status = SessionStatus::QUEUED;
            inner.state.active_run_id = Some(run_id.clone());
            inner.state.updated_at_ms = self.runtime.now_ms();
        }
        operating.starting = true;
        drop(operating);
        let starting = Starting(self);
        let started = start();
        let ambiguous = run.manual
            && matches!(&started, Err(failure) if matches!(failure.fault, crate::rpc::Fault::DeadlineExceeded));
        if ambiguous {
            self.client.abort();
        }
        let mut operating = hold(&self.operating);
        let outcome = (|| -> Result<(RunId, SubmissionId, EventStream), Error> {
            let mut inner = self.lock();
            let turn = match started {
                Ok(turn) if !turn.is_empty() => turn,
                outcome => {
                    inner.active = None;
                    inner.state.active_run_id = None;
                    let (error, closes) = match outcome {
                        Err(failure) => (
                            Error::Harness(format!("start Codex turn: {failure}")),
                            ambiguous || self.client.err().is_some(),
                        ),
                        Ok(_) => (
                            native_protocol(if run.manual {
                                "compact returned no turn id"
                            } else {
                                "turn/start returned no turn id"
                            }),
                            true,
                        ),
                    };
                    if closes {
                        inner.closed = true;
                        inner.state.status = SessionStatus::CLOSED;
                    } else {
                        inner.state.status = SessionStatus::IDLE;
                    }
                    return Err(error);
                }
            };
            if !run.manual {
                inner.effort.clear();
            }
            inner.turns.insert(turn.clone(), run_id.clone());
            run.turn = turn;
            inner.runs.insert(run_id.clone(), run);
            drop(inner);
            let stream = self.journal.follow(run_id.as_str(), 0);
            Ok((
                run_id,
                SubmissionId::from(self.runtime.new_id("submission")),
                stream,
            ))
        })();
        self.finish_start(&mut operating);
        std::mem::forget(starting);
        outcome
    }

    fn finish_start(&self, operating: &mut Operating) {
        operating.compact_turn = None;
        for message in std::mem::take(&mut operating.deferred) {
            self.handle(message);
        }
        operating.starting = false;
        self.idle.notify_all();
    }

    pub fn resume(&self, request: ResumeRequest) -> Result<(Recovery, EventStream), Error> {
        let inner = self.lock();
        let run = inner.runs.get(&request.run_id).ok_or(Error::RunNotFound)?;
        let latest = run.next - 1;
        if request.after_sequence > latest {
            return Err(Error::ReplayCursorFuture);
        }
        let (recovery, replay) = self.journal.resume(
            inner.state.clone(),
            request.run_id.as_str(),
            request.after_sequence,
            latest,
        );
        if let Some(gap) = recovery.replay_gap {
            return Err(Error::ReplayGap(gap));
        }
        Ok((recovery, replay))
    }

    pub fn state(&self) -> Result<SessionState, Error> {
        let inner = self.lock();
        if inner.closed {
            return Err(Error::SessionClosed);
        }
        Ok(inner.state.clone())
    }

    pub fn close(&self) -> Result<(), Error> {
        let _operating = self.operate();
        {
            let mut inner = self.lock();
            if inner.closed {
                return Ok(());
            }
            if inner.active.is_some() {
                return Err(Error::RunActive);
            }
            inner.closed = true;
            inner.state.status = SessionStatus::CLOSED;
            inner.state.active_run_id = None;
            hold(&self.stop).take();
        }
        self.journal.close();
        self.client.close().map_err(Error::harness)
    }
}

impl Session {
    pub(crate) fn new(shared: Shared) -> Self {
        let shared = Arc::new(shared);
        let dispatching = shared.clone();
        std::thread::spawn(move || dispatching.dispatch());
        Self { shared }
    }

    pub fn native_session_id(&self) -> String {
        self.shared.native_session_id()
    }

    pub fn submit(
        &self,
        request: MessageSubmitRequest,
    ) -> Result<(MessageSubmitResponse, EventStream), Error> {
        self.shared.submit(request, &Caller::default())
    }

    pub fn resume(&self, request: ResumeRequest) -> Result<(Recovery, EventStream), Error> {
        self.shared.resume(request)
    }

    pub fn resolve(&self, resolution: InteractionResolution) -> Result<(), Error> {
        self.shared.resolve(resolution, &Caller::default())
    }

    pub fn state(&self) -> Result<SessionState, Error> {
        self.shared.state()
    }

    pub fn close(&self) -> Result<(), Error> {
        self.shared.close()
    }

    pub fn cancel(&self, run_id: &RunId) -> Result<RunCancelResponse, Error> {
        self.shared.cancel(run_id, &Caller::default())
    }

    pub fn update_settings(
        &self,
        request: SessionSettingsUpdateRequest,
    ) -> Result<(SessionSettingsUpdateResponse, SessionState), Error> {
        self.shared.update_settings(request)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        hold(&self.shared.stop).take();
    }
}
