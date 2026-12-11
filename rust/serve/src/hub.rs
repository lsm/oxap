use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use oxap_adapter::{
    CompactRequest, Error, InteractionResolution, OpenRequest, ResumeRequest, SubmitRequest,
    UnsupportedControl, CONTROL_UNSATISFIABLE,
};
use oxap_binding::{Action, Entry, OpenRun, Record, RunAction, RunRecord, Runs, Store};
use oxap_protocol::{
    ActiveRun, Admission, EnvelopeType, InterruptedRun, MessageSubmitRequest,
    MessageSubmitResponse, RecoveryMetadata, RedeliveredRun, RunCancelResponse, RunId, RunStatus,
    SessionCompactResponse, SessionId, SessionState, SessionStatus, SessionTaskCancelResponse,
    SessionTaskOutputResponse, FEATURE_COMPACTION_POLICY, FEATURE_OPEN_REOPEN,
    FEATURE_SESSION_COMPACT, FEATURE_SESSION_REASONING, FEATURE_SKILLS_LIST,
    FEATURE_SKILL_SELECTION, INTERRUPTED_BY_RESTART, MODE_SESSION_OPEN, RELATIONSHIP_PRIMARY,
    SETTLED_BY_INFERRED,
};

use crate::live::{self, Live, Subscription, DEFAULT_STREAM_QUEUE};
use crate::Registry;

pub const DEFAULT_PARTICIPANT: &str = "user";

const GATE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);

const STEER_DRAIN_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum HubError {
    #[error("serve: this hub keeps no session history")]
    NoSessionHistory,
    #[error("no adapter {0:?}")]
    UnknownAdapter(String),
    #[error("no session \"{0}\"")]
    UnknownSession(SessionId),
    #[error("session {:?} already exists", .0.as_str())]
    SessionExists(SessionId),
    #[error("serve: adapter reported state scoped to session {:?}, want {:?}", .got.as_str(), .want.as_str())]
    StateScope { got: SessionId, want: SessionId },
    #[error("the session is closed")]
    ClosedAtOpen(Box<SessionState>),
    #[error(
        "payload session_id {:?} does not match the addressed session {:?}",
        .payload.as_str(),
        .addressed.as_str()
    )]
    ScopeMismatch {
        payload: SessionId,
        addressed: SessionId,
    },
    #[error("withdraw_held names {:?}, which carries no prompt this hub would re-deliver", .0.as_str())]
    UnknownWithdrawal(RunId),
    #[error("the session has no run to replay")]
    NoRunToResume,
    #[error("the open cites a capability revision that is no longer current")]
    StaleRevision { expected: String, current: String },
    #[error("the session is closed")]
    SessionClosed(SessionId),
    #[error("serve: event stream overflowed behind sequence {last_sequence} (run {run_id}); resume with a cursor after it")]
    Overflow { run_id: RunId, last_sequence: u64 },
    #[error(transparent)]
    Adapter(#[from] Error),
    #[error(transparent)]
    Binding(#[from] oxap_binding::Error),
}

#[derive(Default)]
struct Sessions {
    live: BTreeMap<SessionId, Arc<HubSession>>,
    opening: BTreeSet<SessionId>,
}

#[derive(Clone, Default)]
pub struct HubOptions {
    pub bindings: Option<Arc<dyn Store>>,
    pub runs: Option<Arc<dyn Runs>>,
    pub home: String,
    pub stream_queue: usize,
    pub report: Option<Arc<dyn Fn(String) + Send + Sync>>,
}

impl HubOptions {
    fn settle_interrupted(
        &self,
        session: &SessionId,
        left_open: &[OpenRun],
        mut state: SessionState,
    ) -> SessionState {
        let interrupted: Vec<InterruptedRun> = left_open
            .iter()
            .filter(|run| run.started)
            .map(|run| {
                let run_id = RunId::from(run.run_id.as_str());
                self.record_run(session, RunAction::Settled, &run_id, String::new(), "");
                InterruptedRun {
                    run_id,
                    cause: INTERRUPTED_BY_RESTART.into(),
                    settled_by: SETTLED_BY_INFERRED.into(),
                }
            })
            .collect();
        if !interrupted.is_empty() {
            let recovery = state.recovery.get_or_insert_with(|| RecoveryMetadata {
                recovered: true,
                ..RecoveryMetadata::default()
            });
            recovery.interrupted_runs.extend(interrupted);
        }
        state
    }

    pub(crate) fn record_run(
        &self,
        session: &SessionId,
        action: RunAction,
        run: &RunId,
        request: String,
        replaces: &str,
    ) {
        let Some(runs) = &self.runs else {
            return;
        };
        let record = RunRecord {
            action,
            time_ms: now_ms(),
            session_id: session.as_str().into(),
            run_id: run.as_str().into(),
            request,
            replaces: replaces.into(),
            ..RunRecord::default()
        };
        if let (Err(err), Some(report)) = (runs.append_run(record), &self.report) {
            let action = match action {
                RunAction::Admitted => "admitted",
                RunAction::Started => "started",
                RunAction::Settled => "settled",
            };
            report(format!(
                "runs: {action} {} for {}: {err}",
                run.as_str(),
                session.as_str()
            ));
        }
    }

    fn record(&self, record: &Record, action: Action, time_ms: i64) {
        let Some(bindings) = &self.bindings else {
            return;
        };
        if record.session_id.is_empty() {
            return;
        }
        let appended = bindings.append(Entry {
            action,
            time_ms,
            record: record.clone(),
        });
        if let (Err(err), Some(report)) = (appended, &self.report) {
            report(format!(
                "binding: {} for {}: {err}",
                action.as_str(),
                record.session_id
            ));
        }
    }
}

struct Shared {
    registry: Registry,
    sessions: Mutex<Sessions>,
    options: HubOptions,
}

fn held_for_next_start(envelope: &mut oxap_protocol::Envelope) {
    let Ok(mut payload) = envelope.decode_payload::<serde_json::Map<String, serde_json::Value>>()
    else {
        return;
    };
    payload.insert("settled_by".into(), "inferred".into());
    payload.insert("reason".into(), "held for the next start".into());
    if let Ok(raw) = serde_json::value::to_raw_value(&payload) {
        envelope.payload = Some(raw);
    }
}

fn held_prompt(run: &OpenRun) -> bool {
    !run.started && !run.request.is_empty()
}

fn withdrawals(left_open: &[OpenRun], named: &[RunId]) -> Result<BTreeSet<String>, HubError> {
    named
        .iter()
        .map(|id| {
            left_open
                .iter()
                .find(|run| {
                    held_prompt(run) && (run.run_id == id.as_str() || run.root == id.as_str())
                })
                .map(|run| run.run_id.clone())
                .ok_or_else(|| HubError::UnknownWithdrawal(id.clone()))
        })
        .collect()
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

impl Shared {
    fn sessions(&self) -> MutexGuard<'_, Sessions> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn release(&self, entry: &HubSession) {
        let mut sessions = self.sessions();
        if sessions
            .live
            .get(&entry.id)
            .is_some_and(|held| std::ptr::eq(Arc::as_ptr(held), entry))
        {
            sessions.live.remove(&entry.id);
        }
        self.options
            .record(&entry.record(), Action::Closed, now_ms());
    }
}

#[derive(Clone)]
pub struct Hub {
    shared: Arc<Shared>,
}

pub struct Opened {
    pub session: Arc<HubSession>,
    pub state: SessionState,
    pub held: Held,
}

pub struct Held {
    _gates: Vec<std::sync::mpsc::Sender<()>>,
    _published: Option<Published>,
}

impl Held {
    pub fn release(self) {}

    pub(crate) fn published(session: Arc<HubSession>, request: oxap_protocol::EnvelopeId) -> Held {
        Held {
            _gates: Vec::new(),
            _published: Some(Published { session, request }),
        }
    }
}

struct Published {
    session: Arc<HubSession>,
    request: oxap_protocol::EnvelopeId,
}

impl Drop for Published {
    fn drop(&mut self) {
        self.session.published(&self.request);
    }
}

struct Reservation<'a> {
    shared: &'a Shared,
    id: Option<SessionId>,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            self.shared.sessions().opening.remove(&id);
        }
    }
}

fn opens_with(descriptor: &oxap_adapter::Descriptor) -> impl Fn(&str) -> bool + '_ {
    |key| {
        descriptor
            .capabilities
            .effective_support(key)
            .is_some_and(|support| {
                !support.level.is_empty()
                    && support.level != oxap_protocol::SupportLevel::UNAVAILABLE
                    && support.discloses_mode(MODE_SESSION_OPEN)
            })
    }
}

impl Hub {
    pub fn new(registry: Registry) -> Self {
        Self::with_options(registry, HubOptions::default())
    }

    pub fn with_options(registry: Registry, options: HubOptions) -> Self {
        Self {
            shared: Arc::new(Shared {
                registry,
                sessions: Mutex::default(),
                options,
            }),
        }
    }

    pub fn bindings(&self) -> Option<&Arc<dyn Store>> {
        self.shared.options.bindings.as_ref()
    }

    pub fn holds_queued(&self) -> bool {
        self.shared.options.runs.is_some()
    }

    pub fn registry(&self) -> &Registry {
        &self.shared.registry
    }

    pub async fn open(&self, adapter: &str, mut request: OpenRequest) -> Result<Opened, HubError> {
        let implementation = self
            .shared
            .registry
            .lookup(adapter)
            .ok_or_else(|| HubError::UnknownAdapter(adapter.into()))?;
        if request.participant.id.as_str().is_empty() {
            request.participant.id = DEFAULT_PARTICIPANT.into();
        }
        if let Some(admitter) = implementation.admitter() {
            admitter.admit(&request).await?;
        }
        let _reservation = self.reserve(adapter, &request.session_id)?;
        let requested = request.session_id.clone();
        let adopting = request.reopen && request.adopted && !request.native_session_id.is_empty();
        let mut directory = self.shared.registry.working_directory(adapter).to_owned();
        if let (true, Some(bindings), false) =
            (request.reopen, &self.shared.options.bindings, adopting)
        {
            let history = bindings.history(request.session_id.as_str())?;
            let bound = oxap_binding::state(&history)
                .filter(|bound| bound.record.adapter == adapter)
                .ok_or_else(|| HubError::UnknownSession(request.session_id.clone()))?;
            request.native_session_id = bound.record.native_session_id.clone();
            request.bound_model_id = bound.record.model.clone();
            request.adopted = bound.record.adopted;
            let descriptor = implementation.probe().await?;
            let takes = opens_with(&descriptor);
            if request.reasoning_level.is_empty() && takes(FEATURE_SESSION_REASONING) {
                request.reasoning_level = bound.record.reasoning_level.as_str().into();
            }
            if request.compaction_policy.is_none() && takes(FEATURE_COMPACTION_POLICY) {
                request.compaction_policy = bound.record.compaction_policy.clone();
            }
            directory = bound.record.directory.clone();
        }
        let left_open = match (&self.shared.options.runs, request.reopen) {
            (Some(runs), true) => runs.open_runs(request.session_id.as_str())?,
            _ => Vec::new(),
        };
        let withdrawable = if implementation.owns_queued_prompts() {
            &[]
        } else {
            left_open.as_slice()
        };
        let withdraw = withdrawals(withdrawable, &request.withdraw_held)?;
        let asked = request.clone();
        let reloads = asked.reopen && (self.shared.options.bindings.is_some() || adopting);
        let session = match implementation.open(request).await {
            Err(Error::UnknownSession(_)) if reloads => {
                return Err(Error::UnsupportedControl(Box::new(UnsupportedControl {
                    feature: FEATURE_OPEN_REOPEN.into(),
                    reason: CONTROL_UNSATISFIABLE,
                    detail: "the binding names a session the adapter can no longer load".into(),
                    ..UnsupportedControl::default()
                }))
                .into())
            }
            opened => opened?,
        };
        let (state, settled) = match session.state().await {
            Ok(state) => {
                let settled = state.status == SessionStatus::CLOSED;
                (state, settled)
            }
            Err(Error::SessionClosed) => (
                SessionState {
                    session_id: requested,
                    status: SessionStatus::CLOSED,
                    ..SessionState::default()
                },
                true,
            ),
            Err(err) => {
                let _ = session.close().await;
                return Err(err.into());
            }
        };
        let record = {
            let version = match self.shared.options.bindings {
                Some(_) => match implementation.probe().await {
                    Ok(descriptor) => descriptor.capabilities.endpoint.version,
                    Err(_) => String::new(),
                },
                None => String::new(),
            };
            let sources: Vec<String> = asked
                .tool_sources
                .iter()
                .map(|source| source.id.clone())
                .collect();
            let mut record = Record::from_open(
                state.session_id.as_str(),
                adapter,
                &version,
                &state.current_model_id,
                &self.shared.options.home,
                &directory,
                &sources,
            );
            let level = match state.reasoning_level.is_empty() {
                true => &asked.reasoning_level,
                false => &state.reasoning_level,
            };
            record.reasoning_level = level.as_str().into();
            record.adopted = asked.adopted;
            let policy = state.compaction_policy.as_ref();
            record.compaction_policy = policy.or(asked.compaction_policy.as_ref()).cloned();
            record.native_session_id = session.native_session_id().unwrap_or_default();
            record
        };
        let began = if asked.reopen {
            Action::Reopened
        } else {
            Action::Opened
        };
        if settled {
            let _ = session.close().await;
            let _sessions = self.shared.sessions();
            self.shared
                .options
                .record(&record, began, state.updated_at_ms);
            self.shared
                .options
                .record(&record, Action::Closed, now_ms());
            return Err(HubError::ClosedAtOpen(Box::new(state)));
        }
        let entry = Arc::new(HubSession {
            id: state.session_id.clone(),
            adapter: adapter.into(),
            implementation,
            session,
            closed: AtomicBool::new(false),
            hub: Arc::downgrade(&self.shared),
            options: self.shared.options.clone(),
            record: Mutex::new(record),
            live: Mutex::default(),
            gate_moved: std::sync::Condvar::new(),
            created_ms: now_ms(),
            admitting: futures_util::lock::Mutex::new(()),
            settling: futures_util::lock::Mutex::new(()),
            holding: Mutex::default(),
            held: Mutex::default(),
        });
        let added = {
            let mut sessions = self.shared.sessions();
            if sessions.live.contains_key(&entry.id) {
                self.shared
                    .options
                    .record(&entry.record(), Action::Refused, now_ms());
                false
            } else {
                sessions.live.insert(entry.id.clone(), entry.clone());
                self.shared
                    .options
                    .record(&entry.record(), began, state.updated_at_ms);
                true
            }
        };
        if !added {
            let _ = entry.session.close().await;
            return Err(HubError::SessionExists(entry.id.clone()));
        }
        let events = Arc::downgrade(&entry);
        entry
            .session
            .publish_session_events(Arc::new(move |envelope| {
                if let Some(entry) = events.upgrade() {
                    entry.publish_session_event(envelope);
                }
            }));
        let state = self
            .shared
            .options
            .settle_interrupted(&entry.id, &left_open, state);
        let (state, runs) = entry.redeliver(&left_open, &withdraw, state).await;
        Ok(Opened {
            held: Held {
                _gates: runs,
                _published: None,
            },
            session: entry,
            state,
        })
    }

    fn reserve(&self, adapter: &str, id: &SessionId) -> Result<Reservation<'_>, HubError> {
        if id.as_str().is_empty() {
            return Ok(Reservation {
                shared: &self.shared,
                id: None,
            });
        }
        let mut sessions = self.shared.sessions();
        if sessions.live.contains_key(id) || !sessions.opening.insert(id.clone()) {
            let refused = Record::from_open(
                id.as_str(),
                adapter,
                "",
                "",
                &self.shared.options.home,
                "",
                &[],
            );
            self.shared
                .options
                .record(&refused, Action::Refused, now_ms());
            return Err(HubError::SessionExists(id.clone()));
        }
        Ok(Reservation {
            shared: &self.shared,
            id: Some(id.clone()),
        })
    }

    pub fn session_history(
        &self,
        cursor: &str,
        limit: i64,
    ) -> Result<oxap_protocol::SessionListResponse, HubError> {
        let bindings = self
            .shared
            .options
            .bindings
            .as_ref()
            .ok_or(HubError::NoSessionHistory)?;
        let page = oxap_binding::list(&bindings.sessions()?, cursor, limit)?;
        let sessions = page
            .entries
            .into_iter()
            .map(|entry| oxap_protocol::SessionListEntry {
                state: if entry.live() {
                    oxap_protocol::SessionListState::LIVE
                } else {
                    oxap_protocol::SessionListState::CLOSED
                },
                session_id: entry.record.session_id.as_str().into(),
                adapter: entry.record.adapter,
                harness_version: entry.record.harness_version,
                updated_at_ms: entry.time_ms,
                model: entry.record.model,
                directory: entry.record.directory,
            })
            .collect();
        Ok(oxap_protocol::SessionListResponse {
            sessions,
            next_cursor: page.next_cursor,
        })
    }

    pub fn session(&self, id: &SessionId) -> Result<Arc<HubSession>, HubError> {
        self.shared
            .sessions()
            .live
            .get(id)
            .cloned()
            .ok_or_else(|| HubError::UnknownSession(id.clone()))
    }

    async fn cursor_run(
        &self,
        entry: &HubSession,
        id: &SessionId,
        run: Option<RunId>,
    ) -> Result<RunId, HubError> {
        if entry.is_closed() {
            return Err(HubError::SessionClosed(id.clone()));
        }
        match run.filter(|run| !run.as_str().is_empty()) {
            Some(run) => Ok(run),
            None => {
                let active = entry
                    .session
                    .state()
                    .await
                    .ok()
                    .and_then(|state| state.active_run_id);
                active
                    .or_else(|| entry.current_run())
                    .ok_or(HubError::NoRunToResume)
            }
        }
    }

    async fn resume(
        entry: &HubSession,
        run: RunId,
        after: u64,
        subscription: &mut Subscription,
    ) -> Result<(), HubError> {
        let (_, stream) = entry
            .session
            .resume(ResumeRequest {
                run_id: run.clone(),
                after_sequence: after,
            })
            .await
            .inspect_err(|err| entry.closed_by(err))?;
        subscription.replaying(run, stream);
        Ok(())
    }

    pub async fn subscribe_after(
        &self,
        id: &SessionId,
        run: Option<RunId>,
        after: u64,
    ) -> Result<Subscription, HubError> {
        let entry = self.session(id)?;
        let run = self.cursor_run(&entry, id, run).await?;
        let sub = entry
            .with_live(|live| live.subscribe_from(&run))
            .ok_or_else(|| HubError::SessionClosed(id.clone()))?;
        let later = entry.with_live(|live| live.later_runs(&run));
        let mut subscription = Subscription::after(entry.clone(), sub, run.clone(), after);
        Self::resume(&entry, run, after, &mut subscription).await?;
        for run in later {
            Self::resume(&entry, run, 0, &mut subscription).await?;
        }
        Ok(subscription)
    }

    pub async fn subscribe_one_run(
        &self,
        id: &SessionId,
        run: Option<RunId>,
        after: u64,
    ) -> Result<Subscription, HubError> {
        let entry = self.session(id)?;
        let run = self.cursor_run(&entry, id, run).await?;
        let mut subscription = Subscription::one_run(entry.clone(), run.clone(), after);
        Self::resume(&entry, run, after, &mut subscription).await?;
        Ok(subscription)
    }

    pub async fn probe(&self, name: &str) -> Result<oxap_adapter::Descriptor, HubError> {
        let adapter = self
            .shared
            .registry
            .lookup(name)
            .ok_or_else(|| HubError::UnknownAdapter(name.into()))?;
        let descriptor = adapter.probe().await?;
        if descriptor.capability_revision.is_empty() {
            return Err(Error::harness("adapter descriptor carries no capability revision").into());
        }
        Ok(descriptor)
    }

    pub async fn adapters(&self) -> Vec<(String, Result<oxap_adapter::Descriptor, HubError>)> {
        let mut statuses = Vec::new();
        for name in self.shared.registry.names() {
            let probed = self.probe(&name).await;
            statuses.push((name, probed));
        }
        statuses
    }

    pub fn subscribe(&self, id: &SessionId) -> Result<Subscription, HubError> {
        let entry = self.session(id)?;
        let (sub, joined) = entry
            .with_live(Live::subscribe)
            .ok_or_else(|| HubError::SessionClosed(id.clone()))?;
        Ok(Subscription::live(entry, sub, joined))
    }

    pub async fn session_statuses(&self) -> Vec<SessionListing> {
        let mut statuses = Vec::new();
        for entry in self.sessions() {
            let state = entry.state().await;
            if entry.is_closed() {
                continue;
            }
            let (status, active_run_id, active_runs) = match state {
                Ok(state) => (state.status, state.active_run_id, state.active_runs),
                Err(_) => (SessionStatus::ERROR, None, Vec::new()),
            };
            statuses.push(SessionListing {
                session_id: entry.id.clone(),
                adapter: entry.adapter.clone(),
                status,
                active_run_id,
                active_runs,
                created_ms: entry.created_ms,
            });
        }
        statuses
    }

    pub fn sessions(&self) -> Vec<Arc<HubSession>> {
        self.shared.sessions().live.values().cloned().collect()
    }

    pub fn end_subscriptions(&self) {
        for entry in self.sessions() {
            live::finish(entry.with_live(Live::end_subscriptions));
        }
    }

    pub fn close_sessions(&self) -> Vec<(SessionId, HubError)> {
        let mut failed = Vec::new();
        for entry in self.sessions() {
            let mut closed = crate::live::block_on(entry.close());
            for _ in 0..3 {
                if !matches!(closed, Err(HubError::Adapter(Error::RunActive))) {
                    break;
                }
                if let Ok(state) = crate::live::block_on(entry.state()) {
                    let mut runs: Vec<RunId> = state
                        .active_runs
                        .into_iter()
                        .map(|run| run.run_id)
                        .collect();
                    runs.extend(state.active_run_id.filter(|run| !runs.contains(run)));
                    for run in runs {
                        let _ = crate::live::block_on(entry.cancel(run));
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
                closed = crate::live::block_on(entry.close());
            }
            match closed {
                Ok(()) | Err(HubError::Adapter(Error::SessionClosed)) => {}
                Err(err) => failed.push((entry.id().clone(), err)),
            }
        }
        failed
    }
}

struct Reserved<'a>(Option<&'a HubSession>);

impl Drop for Reserved<'_> {
    fn drop(&mut self) {
        if let Some(entry) = self.0.take() {
            live::finish(entry.with_live(Live::release));
        }
    }
}

pub struct HubSession {
    id: SessionId,
    adapter: String,
    implementation: Arc<dyn oxap_adapter::Adapter>,
    session: Box<dyn oxap_adapter::Session>,
    closed: AtomicBool,
    hub: Weak<Shared>,
    options: HubOptions,
    record: Mutex<Record>,
    live: Mutex<Live>,
    pub(crate) gate_moved: std::sync::Condvar,
    created_ms: i64,
    admitting: futures_util::lock::Mutex<()>,
    settling: futures_util::lock::Mutex<()>,
    holding: Mutex<Vec<RunId>>,
    held: Mutex<Vec<RunId>>,
}

#[derive(Clone, Debug)]
pub struct SessionListing {
    pub session_id: SessionId,
    pub adapter: String,
    pub status: SessionStatus,
    pub active_run_id: Option<RunId>,
    pub active_runs: Vec<oxap_protocol::ActiveRun>,
    pub created_ms: i64,
}

impl HubSession {
    async fn redeliver(
        self: &Arc<Self>,
        left_open: &[OpenRun],
        withdraw: &BTreeSet<String>,
        mut state: SessionState,
    ) -> (SessionState, Vec<std::sync::mpsc::Sender<()>>) {
        let mut redelivered = Vec::new();
        let mut held = Vec::new();
        let mut queued = 0;
        let native_queue = self.implementation.owns_queued_prompts();
        for run in left_open
            .iter()
            .filter(|run| !run.started && (native_queue || held_prompt(run)))
        {
            if native_queue {
                if let Err(err) = self.settle_held(&run.run_id) {
                    self.report(format!(
                        "runs: leaving {} for {} to the harness: {err}",
                        run.run_id,
                        self.id.as_str()
                    ));
                }
                continue;
            }
            if withdraw.contains(&run.run_id) {
                if let Err(err) = self.settle_held(&run.run_id) {
                    self.report(format!(
                        "runs: withdrawing {} for {}, held for the next reopen: {err}",
                        run.run_id,
                        self.id.as_str()
                    ));
                    continue;
                }
                redelivered.push(RedeliveredRun {
                    previous_run_id: run.run_id.as_str().into(),
                    run_id: None,
                    root_run_id: run.root.as_str().into(),
                    withdrawn: true,
                });
                continue;
            }
            let mut request: MessageSubmitRequest = match serde_json::from_str(&run.request) {
                Ok(request) => request,
                Err(err) => {
                    self.report(format!(
                        "runs: reading the prompt of {} for {}: {err}",
                        run.run_id,
                        self.id.as_str()
                    ));
                    continue;
                }
            };
            request.session_id = self.id.clone();
            let submit = SubmitRequest {
                request,
                ..SubmitRequest::default()
            };
            let admission = match self.submit_replacing(submit, &run.run_id).await {
                Ok((admission, started)) => {
                    held.extend(started);
                    admission
                }
                Err(err) => {
                    self.report(format!(
                        "runs: re-delivering {} for {}: {err}",
                        run.run_id,
                        self.id.as_str()
                    ));
                    continue;
                }
            };
            queued += 1;
            state.active_runs.push(ActiveRun {
                run_id: admission.run_id.clone().unwrap_or_default(),
                status: RunStatus::QUEUED,
                relationship: RELATIONSHIP_PRIMARY.into(),
                queue_position: Some(queued),
                ..ActiveRun::default()
            });
            redelivered.push(RedeliveredRun {
                previous_run_id: run.run_id.as_str().into(),
                run_id: admission.run_id,
                root_run_id: run.root.as_str().into(),
                withdrawn: false,
            });
        }
        if redelivered.is_empty() {
            return (state, held);
        }
        let recovery = state.recovery.get_or_insert_with(|| RecoveryMetadata {
            recovered: true,
            ..RecoveryMetadata::default()
        });
        recovery.redelivered_runs.extend(redelivered);
        if queued > 0 {
            state.status = SessionStatus::QUEUED;
        }
        (state, held)
    }

    fn settle_held(&self, run_id: &str) -> Result<(), oxap_binding::Error> {
        let Some(runs) = &self.options.runs else {
            return Ok(());
        };
        runs.append_run(RunRecord {
            action: RunAction::Settled,
            time_ms: now_ms(),
            session_id: self.id.as_str().into(),
            run_id: run_id.into(),
            ..RunRecord::default()
        })
    }

    fn report(&self, message: String) {
        if let Some(report) = &self.options.report {
            report(message);
        }
    }

    pub(crate) fn record(&self) -> MutexGuard<'_, Record> {
        self.record.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn record_model(&self, state: &SessionState) {
        let mut record = self.record();
        if !self.is_closed() && record.model != state.current_model_id {
            record.model.clone_from(&state.current_model_id);
            self.options
                .record(&record, Action::Opened, state.updated_at_ms);
        }
    }

    pub fn id(&self) -> &SessionId {
        &self.id
    }

    pub fn created_ms(&self) -> i64 {
        self.created_ms
    }

    pub fn adapter(&self) -> &str {
        &self.adapter
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub(crate) fn mark_closed(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            let capacity = self.stream_queue();
            self.with_live(|live| live.lift(None, capacity));
            self.gate_moved.notify_all();
            live::finish(self.with_live(Live::close));
            match self.hub.upgrade() {
                Some(hub) => hub.release(self),
                None => self
                    .options
                    .record(&self.record(), Action::Closed, now_ms()),
            }
        }
    }

    pub async fn state(&self) -> Result<SessionState, HubError> {
        let state = self.session.state().await.inspect_err(|err| {
            if matches!(err, Error::SessionClosed) {
                self.mark_closed();
            }
        })?;
        if state.session_id != self.id {
            return Err(HubError::StateScope {
                got: state.session_id,
                want: self.id.clone(),
            });
        }
        if state.status == SessionStatus::CLOSED {
            self.mark_closed();
        }
        Ok(state)
    }

    pub(crate) fn with_live<T>(&self, change: impl FnOnce(&mut Live) -> T) -> T {
        change(&mut self.live.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn stream_queue(&self) -> usize {
        match self.options.stream_queue {
            0 => DEFAULT_STREAM_QUEUE,
            queue => queue,
        }
    }

    fn closed_by(&self, err: &Error) {
        if matches!(err, Error::SessionClosed) {
            self.mark_closed();
        }
    }

    pub(crate) fn mark_held(&self, envelope: &mut oxap_protocol::Envelope) {
        let held = envelope.envelope_type == EnvelopeType::RUN_CANCELLED
            && envelope.run_id.as_ref().is_some_and(|run| {
                self.held
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .contains(run)
            });
        if held {
            held_for_next_start(envelope);
        }
    }

    pub(crate) fn record_run_event(&self, envelope: &mut oxap_protocol::Envelope) {
        self.mark_held(envelope);
        let (Some(run), kind) = (envelope.run_id.clone(), envelope.envelope_type.clone()) else {
            return;
        };
        let (run, kind) = (&run, &kind);
        let action = if *kind == EnvelopeType::RUN_STARTED {
            RunAction::Started
        } else if [
            EnvelopeType::RUN_COMPLETED,
            EnvelopeType::RUN_FAILED,
            EnvelopeType::RUN_CANCELLED,
        ]
        .contains(kind)
        {
            RunAction::Settled
        } else {
            return;
        };
        if action == RunAction::Settled && self.release_hold(run) {
            return;
        }
        self.options
            .record_run(&self.id, action, run, String::new(), "");
    }

    fn release_hold(&self, run: &RunId) -> bool {
        let mut holding = self.holding.lock().unwrap_or_else(PoisonError::into_inner);
        let held = holding.contains(run);
        holding.retain(|kept| kept != run);
        held
    }

    pub(crate) fn holds_queued(&self) -> bool {
        self.options.runs.is_some() && !self.implementation.owns_queued_prompts()
    }

    pub(crate) async fn hold(&self, run: RunId) -> bool {
        if self.holds_queued() {
            for list in [&self.holding, &self.held] {
                list.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(run.clone());
            }
        }
        let cancelled = self.cancel(run.clone()).await.is_ok();
        if !cancelled {
            self.release_hold(&run);
            self.held
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .retain(|kept| *kept != run);
        }
        cancelled
    }

    pub fn current_run(&self) -> Option<RunId> {
        self.with_live(|live| live.current())
    }

    pub async fn submit(
        self: &Arc<Self>,
        submit: SubmitRequest,
    ) -> Result<MessageSubmitResponse, HubError> {
        Ok(self.submit_replacing(submit, "").await?.0)
    }

    pub async fn submit_until_published(
        self: &Arc<Self>,
        submit: SubmitRequest,
    ) -> Result<MessageSubmitResponse, HubError> {
        if submit.request.delivery != oxap_protocol::RequestedDeliveryMode::STEER {
            return self.submit(submit).await;
        }
        let serial = self.arm_gate(
            submit.request.target_run_id.clone(),
            submit.envelope_id.clone(),
        );
        let admitted = self.submit(submit).await;
        let (run, boundary) = match &admitted {
            Ok(admission) => (admission.run_id.clone(), admission.target_sequence),
            Err(HubError::Adapter(Error::InvalidSteerTarget {
                run_id,
                target_sequence,
                ..
            })) => (Some(run_id.clone()), *target_sequence),
            Err(_) => (None, None),
        };
        if let Some(serial) = serial {
            let capacity = self.stream_queue();
            self.with_live(|live| live.release_to(serial, run.as_ref(), boundary, capacity));
            if let (Some(run), Some(boundary)) = (&run, boundary) {
                self.await_published_to(run, boundary);
            }
        }
        admitted
    }

    pub fn published(&self, request: &oxap_protocol::EnvelopeId) {
        let capacity = self.stream_queue();
        if self.with_live(|live| live.lift(Some(request), capacity)) {
            self.gate_moved.notify_all();
        }
    }

    fn arm_gate(
        self: &Arc<Self>,
        run: Option<RunId>,
        request: oxap_protocol::EnvelopeId,
    ) -> Option<u64> {
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        while live.gated() && !self.closed.load(Ordering::SeqCst) {
            live = self
                .gate_moved
                .wait(live)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if self.closed.load(Ordering::SeqCst) {
            return None;
        }
        let serial = live.arm(run, request);
        drop(live);
        let entry = Arc::downgrade(self);
        std::thread::spawn(move || {
            std::thread::sleep(GATE_DEADLINE);
            if let Some(entry) = entry.upgrade() {
                let capacity = entry.stream_queue();
                if entry.with_live(|live| live.lift_expired(serial, capacity)) {
                    entry.gate_moved.notify_all();
                }
            }
        });
        Some(serial)
    }

    fn await_published_to(&self, run: &RunId, boundary: u64) {
        let deadline = std::time::Instant::now() + STEER_DRAIN_DEADLINE;
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        while live.seen(run) < boundary && !self.closed.load(Ordering::SeqCst) {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return;
            }
            live = self
                .gate_moved
                .wait_timeout(live, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    pub(crate) fn await_gate(&self, run: &RunId) {
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        while live.gates(run) {
            live = self
                .gate_moved
                .wait(live)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    async fn submit_replacing(
        self: &Arc<Self>,
        submit: SubmitRequest,
        replaces: &str,
    ) -> Result<(MessageSubmitResponse, Option<std::sync::mpsc::Sender<()>>), HubError> {
        if submit.request.session_id != self.id {
            return Err(HubError::ScopeMismatch {
                payload: submit.request.session_id,
                addressed: self.id.clone(),
            });
        }
        if submit.request.skill_choice.is_some() {
            self.require_skill_support(
                FEATURE_SKILL_SELECTION,
                &submit.request.allow_degraded_features,
            )
            .await?;
            if submit.request.delivery == oxap_protocol::RequestedDeliveryMode::STEER {
                return Err(Error::UnsupportedControl(Box::new(UnsupportedControl {
                    feature: FEATURE_SKILL_SELECTION.into(),
                    reason: CONTROL_UNSATISFIABLE,
                    ..UnsupportedControl::default()
                }))
                .into());
            }
        }
        let mut reserved = Reserved(Some(self));
        self.with_live(Live::reserve);
        let request = submit.request.clone();
        let admitting = match self.options.runs {
            Some(_) => Some(self.admitting.lock().await),
            None => None,
        };
        let (admission, stream) = match self.session.submit(submit).await {
            Ok(admitted) => admitted,
            Err(err) => {
                self.closed_by(&err);
                return Err(err.into());
            }
        };
        let at = now_ms();
        self.with_live(|live| {
            live.work
                .submitted(&request.messages, admission.run_id.clone(), at)
        });
        if admission.admission == Admission::STEERED {
            return Ok((admission, None));
        }
        if let Some(run) = &admission.run_id {
            let kept = if !self.implementation.owns_queued_prompts()
                && (admission.admission == Admission::QUEUED || !replaces.is_empty())
            {
                serde_json::to_string(&request).unwrap_or_default()
            } else {
                String::new()
            };
            self.options
                .record_run(&self.id, RunAction::Admitted, run, kept, replaces);
        }
        drop(admitting);
        reserved.0 = None;
        let current = admission.admission != Admission::QUEUED;
        let run = admission.run_id.clone();
        let serial = self.with_live(|live| live.start(run.as_ref(), current));
        let (gate, held) = if replaces.is_empty() {
            (None, None)
        } else {
            let (held, gate) = std::sync::mpsc::channel();
            (Some(gate), Some(held))
        };
        live::read_run(self.clone(), run, serial, current, stream, gate);
        Ok((admission, held))
    }

    pub async fn compact(
        self: &Arc<Self>,
        compact: CompactRequest,
    ) -> Result<SessionCompactResponse, HubError> {
        if compact.request.session_id != self.id {
            return Err(HubError::ScopeMismatch {
                payload: compact.request.session_id,
                addressed: self.id.clone(),
            });
        }
        let Some(compactor) = self.session.compactor() else {
            return Err(
                Error::UnsupportedControl(Box::new(UnsupportedControl::unadvertised(
                    FEATURE_SESSION_COMPACT,
                )))
                .into(),
            );
        };
        let mut reserved = Reserved(Some(self));
        self.with_live(Live::reserve);
        let (admission, stream) = match compactor.compact(compact).await {
            Ok(admitted) => admitted,
            Err(err) => {
                self.closed_by(&err);
                return Err(err.into());
            }
        };
        reserved.0 = None;
        let current = admission.admission != Admission::QUEUED;
        let run = admission.run_id.clone();
        let serial = self.with_live(|live| live.start(run.as_ref(), current));
        live::read_run(self.clone(), run, serial, current, stream, None);
        Ok(admission)
    }

    pub async fn models(
        &self,
        mut request: oxap_protocol::ModelsRequest,
    ) -> Result<oxap_adapter::Catalog, HubError> {
        if !request.session_id.as_str().is_empty() && request.session_id != self.id {
            return Err(HubError::ScopeMismatch {
                payload: request.session_id,
                addressed: self.id.clone(),
            });
        }
        request.session_id = self.id.clone();
        let lister = self.session.model_lister().ok_or_else(|| {
            Error::UnsupportedControl(Box::new(UnsupportedControl::unadvertised(
                oxap_protocol::FEATURE_MODELS_LIST,
            )))
        })?;
        let catalog = lister
            .models(request)
            .await
            .inspect_err(|err| self.closed_by(err))?;
        if catalog.revision.is_empty() {
            return Err(Error::Harness(
                "serve: adapter served a model catalog with no capability revision".into(),
            )
            .into());
        }
        if catalog.models.session_id != self.id {
            return Err(Error::Harness(format!(
                "serve: adapter served a model catalog scoped to session {:?}, want {:?}",
                catalog.models.session_id.as_str(),
                self.id.as_str()
            ))
            .into());
        }
        Ok(catalog)
    }

    async fn require_skill_support(
        &self,
        feature: &str,
        allow_degraded: &[String],
    ) -> Result<(), HubError> {
        let descriptor = self.implementation.probe().await?;
        let support = descriptor
            .capabilities
            .effective_support(feature)
            .filter(|support| {
                !support.level.is_empty()
                    && support.level != oxap_protocol::SupportLevel::UNAVAILABLE
            })
            .ok_or_else(|| crate::gate::unadvertised(feature, ""))?;
        if support.level == oxap_protocol::SupportLevel::DEGRADED
            && !allow_degraded.iter().any(|key| key == feature)
        {
            return Err(Error::DegradedControl(feature.into()).into());
        }
        Ok(())
    }

    pub async fn skills(
        &self,
        mut request: oxap_protocol::SkillsListRequest,
    ) -> Result<oxap_adapter::SkillCatalog, HubError> {
        if !request.session_id.as_str().is_empty() && request.session_id != self.id {
            return Err(HubError::ScopeMismatch {
                payload: request.session_id,
                addressed: self.id.clone(),
            });
        }
        request.session_id = self.id.clone();
        let lister = self
            .session
            .skill_lister()
            .ok_or_else(|| crate::gate::unadvertised(FEATURE_SKILLS_LIST, ""))?;
        self.require_skill_support(FEATURE_SKILLS_LIST, &request.allow_degraded_features)
            .await?;
        let catalog = lister
            .skills(request)
            .await
            .inspect_err(|err| self.closed_by(err))?;
        if catalog.revision.is_empty() {
            return Err(Error::harness(
                "serve: adapter served a skill catalog with no capability revision",
            )
            .into());
        }
        if catalog.skills.session_id != self.id {
            return Err(Error::harness(format!(
                "serve: adapter served a skill catalog scoped to session {:?}, want {:?}",
                catalog.skills.session_id.as_str(),
                self.id.as_str()
            ))
            .into());
        }
        Ok(catalog)
    }

    pub async fn tools(
        &self,
        mut request: oxap_protocol::ToolsListRequest,
    ) -> Result<oxap_adapter::ToolCatalog, HubError> {
        if let Some(payload) = request.session_id.as_ref().filter(|id| **id != self.id) {
            return Err(HubError::ScopeMismatch {
                payload: payload.clone(),
                addressed: self.id.clone(),
            });
        }
        request.session_id = Some(self.id.clone());
        let lister = self
            .session
            .tool_lister()
            .ok_or(Error::ToolCatalogUnavailable)?;
        let catalog = lister
            .tools(request)
            .await
            .inspect_err(|err| self.closed_by(err))?;
        if catalog.revision.is_empty() {
            return Err(Error::Harness(
                "serve: adapter served a tool catalog with no capability revision".into(),
            )
            .into());
        }
        if catalog.tools.session_id.as_ref() != Some(&self.id) {
            return Err(Error::Harness(format!(
                "serve: adapter served a tool catalog scoped to session {:?}, want {:?}",
                catalog
                    .tools
                    .session_id
                    .as_ref()
                    .map(|id| id.as_str())
                    .unwrap_or_default(),
                self.id.as_str()
            ))
            .into());
        }
        Ok(catalog)
    }

    pub async fn resolve(&self, resolution: InteractionResolution) -> Result<(), HubError> {
        let scoped = [
            resolution
                .permission
                .as_ref()
                .map(|permission| &permission.session_id),
            resolution.input.as_ref().map(|input| &input.session_id),
        ];
        if let Some(payload) = scoped.into_iter().flatten().find(|id| **id != self.id) {
            return Err(HubError::ScopeMismatch {
                payload: payload.clone(),
                addressed: self.id.clone(),
            });
        }
        self.session
            .resolve(resolution)
            .await
            .inspect_err(|err| self.closed_by(err))?;
        Ok(())
    }

    pub async fn resolve_call(
        &self,
        resolution: oxap_adapter::CallResolution,
    ) -> Result<oxap_protocol::ActionCallResolveResponse, HubError> {
        if resolution.request.session_id != self.id {
            return Err(HubError::ScopeMismatch {
                payload: resolution.request.session_id,
                addressed: self.id.clone(),
            });
        }
        let resolver = self.session.call_resolver().ok_or_else(|| {
            Error::UnsupportedControl(Box::new(UnsupportedControl::unadvertised(
                oxap_protocol::FEATURE_TOOLS_PROVIDE,
            )))
        })?;
        Ok(resolver
            .resolve_call(resolution)
            .await
            .inspect_err(|err| self.closed_by(err))?)
    }

    pub async fn switch_model(
        &self,
        request: oxap_protocol::SessionModelSwitchRequest,
    ) -> Result<(oxap_protocol::SessionModelSwitchResponse, SessionState), HubError> {
        if request.session_id != self.id {
            return Err(HubError::ScopeMismatch {
                payload: request.session_id,
                addressed: self.id.clone(),
            });
        }
        let switcher = self.session.model_switcher().ok_or_else(|| {
            Error::UnsupportedControl(Box::new(UnsupportedControl::unadvertised(
                oxap_protocol::FEATURE_SESSION_MODEL_SWITCH,
            )))
        })?;
        let (response, state) = switcher
            .switch_model(request)
            .await
            .inspect_err(|err| self.closed_by(err))?;
        if response.session_id != self.id
            || state.session_id != self.id
            || response.model_id != state.current_model_id
        {
            return Err(Error::Harness(format!(
                "serve: adapter reported a model switch outside session {:?}",
                self.id.as_str()
            ))
            .into());
        }
        Ok((response, state))
    }

    pub async fn update_settings(
        &self,
        request: oxap_protocol::SessionSettingsUpdateRequest,
    ) -> Result<(oxap_protocol::SessionSettingsUpdateResponse, SessionState), HubError> {
        if request.session_id != self.id {
            return Err(HubError::ScopeMismatch {
                payload: request.session_id,
                addressed: self.id.clone(),
            });
        }
        let keys = oxap_adapter::open_setting_keys(
            &request.reasoning_level,
            request.compaction_policy.as_ref(),
        );
        let Some(first) = keys.first().copied() else {
            return Err(Error::InvalidSubmission.into());
        };
        let updater = self.session.settings_updater().ok_or_else(|| {
            Error::UnsupportedControl(Box::new(UnsupportedControl {
                field: oxap_adapter::open_setting_field(first).to_owned(),
                ..UnsupportedControl::unadvertised(first)
            }))
        })?;
        let asked_level = request.reasoning_level.clone();
        let asked_policy = request.compaction_policy.clone();
        let _one_update_binds_at_a_time = self.settling.lock().await;
        let (response, state) = updater
            .update_settings(request)
            .await
            .inspect_err(|err| self.closed_by(err))?;
        if response.session_id != self.id || state.session_id != self.id {
            return Err(Error::Harness(format!(
                "serve: adapter reported a settings update outside session {:?}",
                self.id.as_str()
            ))
            .into());
        }
        let mut record = self.record();
        if !self.is_closed() {
            if !asked_level.is_empty() {
                let level = match state.reasoning_level.is_empty() {
                    true => &asked_level,
                    false => &state.reasoning_level,
                };
                record.reasoning_level = level.as_str().into();
            }
            if asked_policy.is_some() {
                record.compaction_policy = state.compaction_policy.clone().or(asked_policy);
            }
            self.options
                .record(&record, Action::Opened, state.updated_at_ms);
        }
        drop(record);
        Ok((response, state))
    }

    pub async fn cancel(&self, run: RunId) -> Result<RunCancelResponse, HubError> {
        Ok(self
            .session
            .cancel(run)
            .await
            .inspect_err(|err| self.closed_by(err))?)
    }

    pub async fn task_output(
        &self,
        task_id: String,
        from: Option<u64>,
    ) -> Result<SessionTaskOutputResponse, HubError> {
        if self.is_closed() {
            return Err(Error::SessionClosed.into());
        }
        if task_id.is_empty() {
            return Err(Error::InvalidSubmission.into());
        }
        let reader = self.session.task_output_reader().ok_or_else(|| {
            Error::UnsupportedControl(Box::new(UnsupportedControl::unadvertised(
                "session.task.output",
            )))
        })?;
        Ok(reader.task_output(task_id, from).await?)
    }

    pub async fn cancel_task(
        &self,
        task_id: String,
    ) -> Result<SessionTaskCancelResponse, HubError> {
        if self.is_closed() {
            return Err(Error::SessionClosed.into());
        }
        if task_id.is_empty() {
            return Err(Error::InvalidSubmission.into());
        }
        let canceller = self.session.task_canceller().ok_or_else(|| {
            Error::UnsupportedControl(Box::new(UnsupportedControl::unadvertised(
                "session.task.cancel",
            )))
        })?;
        Ok(canceller.cancel_task(task_id).await?)
    }

    fn publish_session_event(&self, envelope: oxap_protocol::Envelope) {
        let capacity = self.stream_queue();
        self.with_live(|live| live.publish_session_event(envelope, capacity));
    }

    pub async fn close(&self) -> Result<(), HubError> {
        self.session.close().await?;
        self.mark_closed();
        Ok(())
    }

    pub async fn rollback(&self) -> Result<(), HubError> {
        let closed = self.close().await;
        self.mark_closed();
        closed
    }
}
