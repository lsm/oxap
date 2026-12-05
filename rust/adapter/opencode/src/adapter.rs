use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use futures_channel::oneshot;
use oxap_adapter::runtime::Runtime;
use oxap_adapter::{
    refuse_unadvertised_settings, refuse_unadvertised_tool_sources, refuse_unadvertised_tools,
    Adapter as AdapterContract, BoxFuture, Descriptor, Error, EventStream, InteractionResolution,
    OpenRequest, Recovery, ResumeRequest, Session as SessionContract, SubmitRequest,
    UnsupportedControl,
};
use oxap_protocol::{
    Admission, CapabilityDescriptor, EffectiveDeliveryMode, EndpointDescriptor, FeatureSupport,
    MessageSubmitRequest, MessageSubmitResponse, RequestedDeliveryMode, RunCancelResponse, RunId,
    RunStatus, SessionState, SessionStatus, SupportLevel, FEATURE_DELIVERY_QUEUE,
    FEATURE_OPEN_REOPEN, PROFILE, VERSION,
};

use crate::client::{Client, CreateSessionRequest, Options, Subscription, SubscriptionClose};
use crate::native::{ModelRef, PromptRequest};
use crate::turn::{watch, Turn, Turns};

pub(crate) const ENDPOINT_ID: &str = "opencode.server";

const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Default)]
pub struct Config {
    pub endpoint: String,
    pub options: Options,
    pub agent: String,
    pub model: Option<ModelRef>,
    pub request_timeout: Option<Duration>,
}

#[derive(Clone)]
pub struct Adapter {
    config: Config,
    runtime: Runtime,
}

impl Adapter {
    pub fn new(config: Config) -> Result<Self, Error> {
        Client::new(&config.endpoint, config.options.clone()).map_err(Error::harness)?;
        Ok(Self {
            config,
            runtime: Runtime::default(),
        })
    }

    pub fn with_runtime(mut self, runtime: Runtime) -> Self {
        self.runtime = runtime;
        self
    }

    fn describe(&self) -> Descriptor {
        let pin = oxap_harness::current("opencode").expect("embedded catalog pins OpenCode");
        let features = [
            ("protocol.initialize", SupportLevel::EMULATED),
            ("capabilities", SupportLevel::EMULATED),
            ("session.open", SupportLevel::NATIVE),
            ("session.state", SupportLevel::EMULATED),
            ("session.message.submit", SupportLevel::NATIVE),
            ("run.status", SupportLevel::NATIVE),
            ("run.streaming", SupportLevel::NATIVE),
            ("action.tools", SupportLevel::NATIVE),
            (FEATURE_DELIVERY_QUEUE, SupportLevel::NATIVE),
        ]
        .into_iter()
        .map(|(key, level)| {
            (
                key.to_owned(),
                FeatureSupport {
                    level,
                    ..FeatureSupport::default()
                },
            )
        })
        .collect();
        Descriptor {
            capabilities: CapabilityDescriptor {
                endpoint: EndpointDescriptor {
                    id: ENDPOINT_ID.into(),
                    name: "OpenCode Server Adapter".into(),
                    version: pin.endpoint_version.clone(),
                    adapter: "opencode-http-sse".into(),
                },
                protocol_versions: vec![VERSION.into()],
                profiles: vec![PROFILE.into()],
                features,
                ..CapabilityDescriptor::default()
            },
            capability_revision: format!("{}-tools", pin.capability_revision),
            max_active_runs_per_session: 2,
            ..Descriptor::default()
        }
    }

    fn admit(&self, request: &OpenRequest) -> Result<(), Error> {
        refuse_unadvertised_tool_sources(request, &[])?;
        refuse_unadvertised_tools(request, &[])?;
        if request.participant.id.as_str().is_empty() {
            return Err(Error::InvalidParticipant);
        }
        if request.reopen {
            return Err(Error::UnsupportedControl(Box::new(
                UnsupportedControl::unadvertised(FEATURE_OPEN_REOPEN),
            )));
        }
        refuse_unadvertised_settings(request, &self.describe().capabilities)
    }

    fn open_native(self, request: OpenRequest) -> Result<Box<dyn SessionContract>, Error> {
        let revision = self.describe().capability_revision;
        let timeout = self
            .config
            .request_timeout
            .unwrap_or(DEFAULT_REQUEST_TIMEOUT);
        let client = Client::new(&self.config.endpoint, self.config.options)
            .map_err(Error::harness)?
            .with_request_timeout(timeout);
        let info = client
            .create_session(&CreateSessionRequest {
                agent: self.config.agent,
                model: self.config.model,
                ..CreateSessionRequest::default()
            })
            .map_err(|error| Error::harness(format!("create OpenCode session: {error}")))?;
        let subscription = client.subscribe(&info.id, timeout).map_err(|error| {
            Error::harness(format!("subscribe OpenCode session events: {error}"))
        })?;
        let state = SessionState {
            session_id: if request.session_id.as_str().is_empty() {
                self.runtime.new_id("session").into()
            } else {
                request.session_id
            },
            status: SessionStatus::IDLE,
            current_model_id: model_id(info.model),
            updated_at_ms: self.runtime.now_ms(),
            ..SessionState::default()
        };
        Ok(Box::new(Session {
            native_id: info.id,
            state,
            runtime: self.runtime,
            revision,
            native: Mutex::new(Some(Arc::new(NativeSession::start(client, subscription)?))),
        }))
    }
}

impl AdapterContract for Adapter {
    fn owns_queued_prompts(&self) -> bool {
        true
    }

    fn probe(&self) -> BoxFuture<'_, Descriptor> {
        Box::pin(async { Ok(self.describe()) })
    }

    fn open(&self, request: OpenRequest) -> BoxFuture<'_, Box<dyn SessionContract>> {
        Box::pin(async move {
            self.admit(&request)?;
            let adapter = self.clone();
            let (send, opened) = oneshot::channel();
            std::thread::Builder::new()
                .spawn(move || {
                    let _ = send.send(adapter.open_native(request));
                })
                .map_err(Error::harness)?;
            opened.await.map_err(Error::harness)?
        })
    }
}

fn model_id(model: Option<ModelRef>) -> String {
    match model {
        Some(model) if !model.id.is_empty() && !model.provider_id.is_empty() => {
            format!("{}/{}", model.provider_id, model.id)
        }
        Some(model) => model.id,
        None => String::new(),
    }
}

struct Session {
    native_id: String,
    state: SessionState,
    runtime: Runtime,
    revision: String,
    native: Mutex<Option<Arc<NativeSession>>>,
}

struct NativeSession {
    client: Client,
    closer: SubscriptionClose,
    reader: Mutex<Option<JoinHandle<()>>>,
    posting: Mutex<()>,
    turns: Arc<Mutex<Turns>>,
}

impl NativeSession {
    fn start(client: Client, mut subscription: Subscription) -> Result<Self, Error> {
        let closer = subscription.close_handle().map_err(Error::harness)?;
        let turns = Arc::new(Mutex::new(Turns::default()));
        let observed = turns.clone();
        let reader = std::thread::Builder::new()
            .spawn(move || watch(subscription, &observed))
            .map_err(Error::harness)?;
        Ok(Self {
            client,
            closer,
            reader: Mutex::new(Some(reader)),
            posting: Mutex::new(()),
            turns,
        })
    }

    fn closed(&self) -> bool {
        self.reader
            .lock()
            .unwrap()
            .as_ref()
            .is_none_or(JoinHandle::is_finished)
    }

    fn close(&self) -> Result<(), Error> {
        self.client.close();
        self.closer.close().map_err(Error::harness)?;
        if let Some(reader) = self.reader.lock().unwrap().take() {
            reader
                .join()
                .map_err(|_| Error::harness("OpenCode event reader panicked"))?;
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(native) = self.native.lock().unwrap().take() {
            let _ = native.close();
        }
    }
}

impl SessionContract for Session {
    fn submit(
        &self,
        request: SubmitRequest,
    ) -> BoxFuture<'_, (MessageSubmitResponse, EventStream)> {
        Box::pin(async move {
            let request = request.request;
            if request.session_id.as_str().is_empty() {
                return Err(Error::InvalidSubmission);
            }
            if request.session_id != self.state.session_id {
                return Err(Error::UnknownSession(request.session_id));
            }
            let native = self
                .native
                .lock()
                .unwrap()
                .clone()
                .ok_or(Error::SessionClosed)?;
            let native_id = self.native_id.clone();
            let state = self.state.clone();
            let revision = self.revision.clone();
            let runtime = self.runtime.clone();
            let (reply, submitted) = oneshot::channel();
            std::thread::Builder::new()
                .spawn(move || {
                    let result =
                        submit_native(&native, &native_id, state, revision, runtime, request);
                    let _ = reply.send(result);
                })
                .map_err(Error::harness)?;
            submitted.await.map_err(Error::harness)?
        })
    }

    fn state(&self) -> BoxFuture<'_, SessionState> {
        Box::pin(async {
            let native = self.native.lock().unwrap();
            let native = native
                .as_ref()
                .filter(|native| !native.closed())
                .ok_or(Error::SessionClosed)?;
            let mut state = self.state.clone();
            native.turns.lock().unwrap().project(&mut state);
            if !state.active_runs.is_empty() {
                state.updated_at_ms = self.runtime.now_ms();
            }
            Ok(state)
        })
    }

    fn resolve(&self, _: InteractionResolution) -> BoxFuture<'_, ()> {
        Box::pin(async { Err(Error::InteractionNotFound) })
    }

    fn cancel(&self, _: RunId) -> BoxFuture<'_, RunCancelResponse> {
        Box::pin(async { Err(Error::RunNotFound) })
    }

    fn resume(&self, _: ResumeRequest) -> BoxFuture<'_, (Recovery, EventStream)> {
        Box::pin(async { Err(Error::RunNotFound) })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            let native = self.native.lock().unwrap().take();
            match native {
                Some(native) => native.close(),
                None => Ok(()),
            }
        })
    }

    fn native_session_id(&self) -> Option<String> {
        Some(self.native_id.clone())
    }
}

fn submit_native(
    session: &NativeSession,
    native_id: &str,
    state: SessionState,
    revision: String,
    runtime: Runtime,
    request: MessageSubmitRequest,
) -> Result<(MessageSubmitResponse, EventStream), Error> {
    let _posting = session.posting.try_lock().map_err(|_| Error::RunActive)?;
    if session.closed() {
        return Err(Error::SessionClosed);
    }
    let id = runtime.new_id("opencode-message");
    let id = if id.starts_with("msg_") {
        id
    } else {
        format!("msg_{id}")
    };
    let mut turns = session.turns.lock().unwrap();
    let busy = turns.active.is_some();
    let prompt = PromptRequest::from_submission(id, &request, busy)?;
    if turns.queued.is_some() {
        return Err(Error::RunActive);
    }
    let queued = prompt.delivery == "queue";
    let run_id: RunId = runtime.new_id("run").into();
    let submission_id = runtime.new_id("submission").into();
    let new_turn = || {
        Turn::new(
            &state,
            run_id.clone(),
            prompt.id.clone(),
            revision.clone(),
            runtime.clone(),
        )
    };
    let (turn, stream) = new_turn();
    if queued {
        turns.queued = Some(turn);
    } else {
        turns.active = Some(turn);
    }
    drop(turns);
    let (admission, effective_delivery, status, message_ids, stream) =
        match session.client.prompt(native_id, &prompt) {
            Ok(receipt) => {
                session.turns.lock().unwrap().mark_admitted(&run_id);
                let (admission, delivery, status) = if queued {
                    (
                        Admission::QUEUED,
                        EffectiveDeliveryMode::QUEUE,
                        RunStatus::QUEUED,
                    )
                } else {
                    (
                        Admission::STARTED,
                        EffectiveDeliveryMode::START,
                        RunStatus::RUNNING,
                    )
                };
                (admission, delivery, status, vec![receipt.id.into()], stream)
            }
            Err(error) => {
                let _ = session.close();
                let (failed, failure_stream) = new_turn();
                failed.admission_failed(error)?;
                (
                    Admission::QUEUED,
                    EffectiveDeliveryMode::QUEUE,
                    RunStatus::QUEUED,
                    Vec::new(),
                    failure_stream,
                )
            }
        };
    Ok((
        MessageSubmitResponse {
            session_id: state.session_id,
            accepted: true,
            submission_id,
            requested_delivery: if request.delivery.is_empty() {
                RequestedDeliveryMode::AUTO
            } else {
                request.delivery
            },
            delivery_resolution: if busy {
                "session_busy".into()
            } else {
                String::new()
            },
            effective_delivery,
            admission,
            run_id: Some(run_id),
            status,
            model_id: state.current_model_id,
            message_ids,
            ..MessageSubmitResponse::default()
        },
        stream,
    ))
}
