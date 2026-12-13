use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use oxap_adapter::gojson::{decode, go_quote, Decode};
use oxap_adapter::runtime::Runtime;
use oxap_adapter::{
    refuse_unadvertised_settings, refuse_unadvertised_tool_sources, refuse_unadvertised_tools,
    Descriptor, Error, JournalDescriptor, OpenRequest, UnsupportedControl, CONTROL_UNSATISFIABLE,
};
use oxap_protocol::{
    CapabilityDescriptor, CompactionKind, EndpointDescriptor, FeatureSupport, ReasoningLevel,
    RecoveryMetadata, SessionState, SessionStatus, SupportLevel, ToolSourceDescriptor,
    FEATURE_COMPACTION_POLICY, FEATURE_CONTENT_IMAGE, FEATURE_INSTRUCTIONS,
    FEATURE_MODEL_SELECTION, FEATURE_OPEN_REOPEN, FEATURE_SESSION_REASONING,
    FEATURE_STRUCTURED_OUTPUT, FEATURE_TOOL_SELECTION, MODE_SESSION_LIVE, MODE_SESSION_OPEN,
    PROFILE, SCOPE_RUN, TOOL_SOURCE_REMOTE, VERSION,
};
use serde::Serialize;
use serde_json::{json, Value};

use crate::caller::Caller;
use crate::client::{Client, ClientFactory};
use crate::images::ImageModels;
use crate::native::{
    ThreadResumeParams, ThreadResumeResponse, ThreadStartParams, ThreadStartResponse,
    METHOD_THREAD_RESUME, METHOD_THREAD_START,
};
use crate::permissions::confirm;
use crate::process::{ClientInfo, ProcessConfig, ProcessFactory};
use crate::rpc::{self, error, Fault};
use crate::selection::{feature as selection_feature, Selection};
use crate::session::{Session, Shared, TurnRoute};
use crate::skills;

pub(crate) const ENDPOINT_ID: &str = "codex.app-server";
const DEFAULT_JOURNAL_CAPACITY: usize = 256;
const CLIENT_VERSION: &str = "0.1";

#[derive(Clone, Default)]
pub struct Config {
    pub factory: Option<Arc<dyn ClientFactory>>,
    pub process: ProcessConfig,
    pub model: String,
    pub approval_policy: String,
    pub sandbox: String,
    pub resume_thread_id: String,
    pub journal_capacity: usize,
    pub runtime: Runtime,
}

pub struct McpSource {
    pub id: String,
    pub url: String,
    pub http_headers: BTreeMap<String, String>,
}

#[derive(Clone)]
pub struct Adapter {
    config: Config,
    factory: Arc<dyn ClientFactory>,
    images: Arc<OnceLock<Arc<ImageModels>>>,
}

pub fn pin() -> &'static oxap_harness::Version {
    oxap_harness::current("codex-app-server").expect("embedded catalog pins codex-app-server")
}

impl Adapter {
    pub fn new(mut config: Config) -> Result<Self, Error> {
        if config.factory.is_none() && config.process.path.is_empty() {
            return Err(Error::Harness(
                "codex app-server adapter: factory or executable is required".into(),
            ));
        }
        if config.journal_capacity == 0 {
            config.journal_capacity = DEFAULT_JOURNAL_CAPACITY;
        }
        let factory = config.factory.clone().unwrap_or_else(|| {
            let mut process = config.process.clone();
            process
                .args
                .extend(["-c".into(), "thread_unload_delay_secs=0".into()]);
            process.client_info = ClientInfo {
                name: "oxap".into(),
                version: CLIENT_VERSION.into(),
                ..ClientInfo::default()
            };
            Arc::new(ProcessFactory(process))
        });
        let images = if config.factory.is_some() {
            OnceLock::from(Arc::new(ImageModels::default()))
        } else {
            OnceLock::new()
        };
        Ok(Self {
            config,
            factory,
            images: Arc::new(images),
        })
    }

    pub fn open(&self, request: OpenRequest) -> Result<Session, Error> {
        self.open_with_sources(request, &[])
    }

    pub fn open_with_sources(
        &self,
        request: OpenRequest,
        sources: &[McpSource],
    ) -> Result<Session, Error> {
        self.open_as(request, &Caller::default(), sources)
    }

    pub(crate) fn open_as(
        &self,
        request: OpenRequest,
        caller: &Caller,
        sources: &[McpSource],
    ) -> Result<Session, Error> {
        refuse_unadvertised_tool_sources(&request, &[])?;
        refuse_unadvertised_tools(&request, &[])?;
        let descriptor = self.describe();
        refuse_unadvertised_settings(&request, &descriptor.capabilities)?;
        let mut settings = thread_config(&request)?;
        let mut public_sources = Vec::with_capacity(sources.len());
        if !sources.is_empty() {
            let mut servers = serde_json::Map::new();
            for source in sources {
                if source.id.is_empty() || source.url.is_empty() || servers.contains_key(&source.id)
                {
                    return Err(Error::InvalidResolution);
                }
                let mut server = json!({"url": source.url});
                if !source.http_headers.is_empty() {
                    server["http_headers"] = json!(source.http_headers);
                }
                servers.insert(source.id.clone(), server);
                public_sources.push(ToolSourceDescriptor {
                    id: source.id.clone(),
                    kind: TOOL_SOURCE_REMOTE.into(),
                    protocol: "mcp".into(),
                    endpoint: source.url.clone(),
                    ..ToolSourceDescriptor::default()
                });
            }
            settings.insert("mcp_servers".into(), Value::Object(servers));
        }
        if request.participant.id.as_str().is_empty() {
            return Err(Error::InvalidParticipant);
        }
        let client = self
            .factory
            .start(None, caller.cancelled())
            .map_err(Error::harness)?;
        let fail = |failure: Error| {
            let _ = client.close();
            failure
        };
        let mut thread_id = self.config.resume_thread_id.clone();
        if request.reopen {
            thread_id.clone_from(&request.native_session_id);
            if thread_id.is_empty() {
                return Err(fail(reopen_refused(
                    "no Codex thread is bound to this session",
                )));
            }
        }
        let mut model = self.config.model.clone();
        let mut native_model = String::new();
        let mut level = request.reasoning_level.clone();
        let mut recovery = None;
        let start = ThreadStartParams {
            model: self.config.model.clone(),
            cwd: self.config.process.dir.clone(),
            approval_policy: self.config.approval_policy.clone(),
            sandbox: self.config.sandbox.clone(),
            config: settings,
            ephemeral: false,
        };
        let mut skill_directory = start.cwd.clone();
        let mut selection = Selection::new(start.clone(), !thread_id.is_empty());
        if thread_id.is_empty() {
            if let Some(message) = &request.message {
                selection
                    .prepare_open(
                        &*self.factory,
                        caller,
                        message.submit(request.session_id.clone()),
                    )
                    .map_err(fail)?;
            }
            let mut config = selection
                .config(&*client, &selection.disabled)
                .map_err(fail)?;
            skills::add_config(&*client, &start.cwd, &mut config, &selection.skills)
                .map_err(fail)?;
            let params = ThreadStartParams {
                config,
                ..start.clone()
            };
            let response: ThreadStartResponse = caller
                .call(&client, || call(&*client, METHOD_THREAD_START, &params))
                .map_err(|failure| {
                    fail(Error::Harness(if sources.is_empty() {
                        format!("start Codex thread: {failure}")
                    } else {
                        "Codex thread/start failed with attached MCP sources".into()
                    }))
                })?;
            thread_id = response.thread.id;
            native_model = response.model;
            if !response.cwd.is_empty() {
                skill_directory = response.cwd;
            }
            if thread_id.is_empty() {
                return Err(fail(native_protocol("thread/start returned no thread id")));
            }
        } else {
            let params = ThreadResumeParams {
                thread_id: thread_id.clone(),
                cwd: self.config.process.dir.clone(),
                approval_policy: self.config.approval_policy.clone(),
                sandbox: self.config.sandbox.clone(),
                config: start.config.clone(),
            };
            let response: ThreadResumeResponse = caller
                .call(&client, || call(&*client, METHOD_THREAD_RESUME, &params))
                .map_err(|failure| {
                    let detail = if sources.is_empty() {
                        format!("resume Codex thread: {failure}")
                    } else {
                        "Codex thread/resume failed with attached MCP sources".into()
                    };
                    fail(match failure.fault {
                        Fault::Remote { .. } if request.reopen && sources.is_empty() => {
                            reopen_refused(&format!(
                                "Codex could not load the bound thread: {failure}"
                            ))
                        }
                        Fault::Remote { .. } if request.reopen => reopen_refused(&detail),
                        _ => Error::Harness(detail),
                    })
                })?;
            if response.thread.id != thread_id {
                return Err(fail(native_protocol(&format!(
                    "thread/resume returned unexpected thread id {}",
                    go_quote(&response.thread.id)
                ))));
            }
            if let Err(detail) = confirm(&params, &response) {
                return Err(fail(if request.reopen {
                    reopen_refused(&detail)
                } else {
                    Error::Harness(format!("resume Codex thread: {detail}"))
                }));
            }
            if !response.cwd.is_empty() {
                skill_directory = response.cwd;
            }
            if !response.model.is_empty() {
                model = response.model;
            }
            if level.is_empty() {
                level = reasoning_level(&response.reasoning_effort);
            }
            if request.reopen {
                recovery = Some(RecoveryMetadata {
                    recovered: true,
                    ..RecoveryMetadata::default()
                });
            }
        }
        let session_id = if request.session_id.as_str().is_empty() {
            self.config.runtime.new_id("session").into()
        } else {
            request.session_id
        };
        let state = SessionState {
            session_id,
            status: SessionStatus::IDLE,
            current_model_id: if model.is_empty() {
                native_model
            } else {
                model.clone()
            },
            updated_at_ms: self.config.runtime.now_ms(),
            recovery,
            sources: public_sources,
            reasoning_level: level,
            compaction_policy: request.compaction_policy,
            ..SessionState::default()
        };
        Ok(Session::new(Shared::new(
            client,
            thread_id,
            request.participant.id.clone(),
            TurnRoute {
                model,
                skill_directory,
                selection: std::sync::Mutex::new(selection),
                images: self.images().clone(),
                revision: descriptor.capability_revision,
                frame_limit: if self.config.process.frame_limit == 0 {
                    oxap_adapter::jsonrpc::DEFAULT_FRAME_LIMIT
                } else {
                    self.config.process.frame_limit
                },
            },
            self.config.runtime.clone(),
            self.config.journal_capacity,
            state,
        )))
    }

    fn images(&self) -> &Arc<ImageModels> {
        self.images.get_or_init(|| {
            Arc::new(ImageModels::discover(
                &*self.factory,
                &self.config.model,
                &self.config.process.dir,
            ))
        })
    }

    pub fn describe(&self) -> Descriptor {
        let images = self.images();
        let model = if self.config.model.is_empty() {
            &images.default_model
        } else {
            &self.config.model
        };
        let mut features = features();
        let mut revision = format!("{}-compact", pin().capability_revision);
        if images.supports(model) {
            features.insert(FEATURE_CONTENT_IMAGE.into(), FeatureSupport {
                level: SupportLevel::NATIVE,
                reason: "inline image input on the configured model; a per-turn model must also advertise image input".into(),
                ..FeatureSupport::default()
            });
            revision.push_str("-image");
        }
        Descriptor {
            capabilities: CapabilityDescriptor {
                endpoint: EndpointDescriptor {
                    id: ENDPOINT_ID.into(),
                    name: "Codex app-server Adapter".into(),
                    version: pin().endpoint_version.clone(),
                    adapter: "codex-appserver-stdio".into(),
                },
                protocol_versions: vec![VERSION.into()],
                profiles: vec![PROFILE.into()],
                features,
                ..CapabilityDescriptor::default()
            },
            capability_revision: revision,
            journal: JournalDescriptor {
                scope: "session".into(),
                persistence: "process_memory".into(),
                replay: SupportLevel::DEGRADED,
                capacity: self.config.journal_capacity,
            },
            max_active_runs_per_session: 1,
            interactive_gates: true,
            cancellation_target: "run".into(),
            cancellation_implementation: "native_turn_interrupt".into(),
        }
    }
}

fn reopen_refused(detail: &str) -> Error {
    Error::UnsupportedControl(Box::new(UnsupportedControl {
        feature: FEATURE_OPEN_REOPEN.into(),
        reason: CONTROL_UNSATISFIABLE,
        detail: detail.into(),
        ..UnsupportedControl::default()
    }))
}

pub(crate) fn native_protocol(detail: &str) -> Error {
    Error::Harness(format!(
        "codex app-server adapter: invalid native protocol observation: {detail}"
    ))
}

pub(crate) fn call<T: Decode>(
    client: &dyn Client,
    method: &str,
    params: &impl Serialize,
) -> Result<T, rpc::Error> {
    let params = serde_json::value::to_raw_value(params)
        .map_err(|failure| error(Fault::Encode(failure.to_string())))?;
    decode_reply(method, &client.call(method, params, None)?)
}

pub(crate) fn decode_reply<T: Decode>(
    method: &str,
    result: &serde_json::value::RawValue,
) -> Result<T, rpc::Error> {
    decode(result.get().as_bytes()).map_err(|failure| {
        error(Fault::Decode {
            method: method.into(),
            detail: failure.to_string(),
        })
    })
}

pub(crate) fn features() -> BTreeMap<String, FeatureSupport> {
    let feature = |level, reason: &str| FeatureSupport {
        level,
        reason: reason.into(),
        ..FeatureSupport::default()
    };
    let native = || feature(SupportLevel::NATIVE, "");
    let normalized = "only pinned command, file-change, and MCP item families are normalized";
    [
        ("protocol.initialize", native()),
        ("capabilities", native()),
        ("session.open", native()),
        ("session.state", native()),
        ("session.compact", feature(SupportLevel::DEGRADED, "thread/compact/start takes only a thread id. Focus requires consent to ignore it and continue is unsupported.")),
        ("run.compaction", feature(SupportLevel::NATIVE, "requested and automatic context compactions")),
        ("session.message.submit", native()),
        ("session.message.delivery.auto", native()),
        (FEATURE_MODEL_SELECTION, FeatureSupport {
            scope: SCOPE_RUN.into(),
            ..feature(SupportLevel::NATIVE, "turn/start carries the model for one turn")
        }),
        (FEATURE_INSTRUCTIONS, feature(SupportLevel::UNAVAILABLE, "this pin exposes no per-turn instruction override")),
        ("run.skill_selection", FeatureSupport {
            scope: SCOPE_RUN.into(),
            ..feature(SupportLevel::DEGRADED, skills::REASON)
        }),
        ("skills.list", native()),
        (FEATURE_TOOL_SELECTION, selection_feature()),
        (FEATURE_STRUCTURED_OUTPUT, feature(SupportLevel::NATIVE, "turn/start.outputSchema constrains the turn's final assistant message")),
        ("run.streaming", native()),
        ("run.status", native()),
        ("run.cancel", feature(SupportLevel::NATIVE, "turn/interrupt targets an exact native thread and turn; settlement is asynchronous")),
        ("run.resume", feature(SupportLevel::DEGRADED, "thread/resume restores native attachment; canonical replay is bounded process memory")),
        ("run.reconciliation", feature(SupportLevel::EMULATED, "state is the adapter's canonical projection of native observations")),
        ("run.replay", feature(SupportLevel::DEGRADED, "only adapter-emitted events in bounded process memory are replayable")),
        ("action.tools", feature(SupportLevel::DEGRADED, normalized)),
        ("action.tools.execute", feature(SupportLevel::DEGRADED, normalized)),
        ("action.tools.list", feature(SupportLevel::DEGRADED, "MCP tools only")),
        ("action.permissions", feature(SupportLevel::NATIVE, "command and file-change reverse approvals are correlated and round-trip once")),
        ("user_input", feature(SupportLevel::DEGRADED, "Codex option questions normalize to OXAP single-choice input")),
        (FEATURE_OPEN_REOPEN, feature(SupportLevel::NATIVE, "thread/resume reloads the thread the session's binding names and reports the model it resumed under")),
        (FEATURE_SESSION_REASONING, FeatureSupport {
            modes: vec![MODE_SESSION_OPEN.into(), MODE_SESSION_LIVE.into()],
            ..feature(SupportLevel::NATIVE, "thread/start's config sets model_reasoning_effort, and a live change rides the next turn/start's effort, which Codex keeps for the turns after it; off is Codex's none")
        }),
        (FEATURE_COMPACTION_POLICY, FeatureSupport {
            modes: vec![MODE_SESSION_OPEN.into()],
            ..feature(SupportLevel::NATIVE, "thread/start's config sets model_auto_compact_token_limit for tokens; Codex has no off, and its share applies only at a turn's end, so both are refused")
        }),
    ]
    .into_iter()
    .map(|(key, support)| (key.to_owned(), support))
    .collect()
}

pub fn thread_config(request: &OpenRequest) -> Result<BTreeMap<String, Value>, Error> {
    let mut config = BTreeMap::new();
    if !request.reasoning_level.is_empty() {
        config.insert(
            "model_reasoning_effort".into(),
            Value::from(effort(&request.reasoning_level)),
        );
    }
    if let Some(policy) = &request.compaction_policy {
        if policy.kind == CompactionKind::TOKENS {
            config.insert(
                "model_auto_compact_token_limit".into(),
                Value::from(policy.tokens),
            );
        } else if policy.kind != CompactionKind::AUTO {
            return Err(Error::UnsupportedControl(Box::new(UnsupportedControl {
                feature: FEATURE_COMPACTION_POLICY.into(),
                reason: CONTROL_UNSATISFIABLE,
                field: "compaction_policy".into(),
                detail: "Codex takes a token limit only; it has no off, and its share applies only at a turn's end".into(),
                ..UnsupportedControl::default()
            })));
        }
    }
    Ok(config)
}

pub fn effort(level: &ReasoningLevel) -> &str {
    if *level == ReasoningLevel::OFF {
        "none"
    } else {
        level.as_str()
    }
}

pub fn reasoning_level(effort: &str) -> ReasoningLevel {
    if effort == "none" {
        return ReasoningLevel::OFF;
    }
    let level = ReasoningLevel::from(effort);
    if level.is_known() && level != ReasoningLevel::OFF {
        level
    } else {
        ReasoningLevel::default()
    }
}
