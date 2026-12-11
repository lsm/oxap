use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::unbounded;
use oxap_adapter::runtime::Runtime;
use oxap_adapter::{
    refuse_unadvertised_settings, transcript_page, Adapter as AdapterContract, BoxFuture,
    Descriptor, Error, JournalDescriptor, NativeReadRequest, NativeReader, NativeTurn, OpenRequest,
    Session as SessionContract, TranscriptLoader, TranscriptRequest, UnsupportedControl,
};
use oxap_agent::{Cancel, Config};
use oxap_protocol::{
    CapabilityDescriptor, CapabilityLimits, EndpointDescriptor, FeatureSupport, SupportLevel,
    TranscriptLoadResponse, FEATURE_COMPACTION_POLICY, FEATURE_DELIVERY_QUEUE,
    FEATURE_DELIVERY_STEER, FEATURE_MODELS_LIST, FEATURE_MODEL_SELECTION, FEATURE_OPEN_REOPEN,
    FEATURE_RUN_COMPACTION, FEATURE_SESSION_COMPACT, FEATURE_SESSION_MODEL_SWITCH,
    FEATURE_SESSION_REASONING, FEATURE_TOOLS_LIST, FEATURE_TOOLS_PROVIDE, FEATURE_TOOL_SELECTION,
    FEATURE_TOOL_SOURCES_ATTACH, FEATURE_TRANSCRIPT_LOAD, MODE_SESSION_LIVE, MODE_SESSION_OPEN,
    PROFILE, VERSION,
};
use oxap_provider::{Model, ToolCall, ToolResult};
use oxap_tools::artifact::ArtifactStore;
use oxap_tools::mcp::ServerConfig;
use oxap_tools::tool::shell_job_tool;

use crate::cwd::carried;
use crate::input;
use crate::permission::{gate, FEATURE_PERMISSIONS};
use crate::provided;
use crate::saved;
use crate::session::{model_ref, Session};
use crate::settings::Settings;
use crate::tools::{attach_support, native_source, Reach, SessionTools};
use crate::{PermissionMode, CAPABILITY_REVISION, ENDPOINT_ID};

pub(crate) const JOURNAL_CAPACITY: usize = 1 << 16;
pub(crate) const QUEUE_CAPACITY: usize = 8;

const NATIVE: [&str; 16] = [
    "protocol.initialize",
    "capabilities",
    "session.open",
    "session.message.submit",
    "session.message.delivery.auto",
    FEATURE_DELIVERY_QUEUE,
    "run.streaming",
    "run.status",
    "content.reasoning",
    "action.tools",
    "action.tools.execute",
    FEATURE_TOOLS_LIST,
    FEATURE_SESSION_MODEL_SWITCH,
    "session.task.output",
    "session.task.cancel",
    "session.tasks",
];

const EXPLAINED: [(&str, &str); 6] = [
    input::FEATURE,
    (FEATURE_RUN_COMPACTION, "the loop compacts between turns once its estimate of the history reaches the session's threshold, and on request, summarizing it with the run's model; it does not compact on a provider's overflow"),
    (FEATURE_SESSION_COMPACT, "a compaction is a run of its own in which the loop summarizes the history with the session's model, the focus as its instructions, admitted under submit's rules; continue is refused"),
    ("run.cancel", "cancelling a run leaves its session open"),
    (FEATURE_DELIVERY_STEER, "guidance joins the running loop after its current tool result or turn; guidance still waiting when the run ends is dropped"),
    (FEATURE_PERMISSIONS, "ask mode waits for the declared responder, and approve_always or reject_always settles a call that names a path or a command for the rest of the session; bypass mode skips prompts"),
];

const DEGRADED: [(&str, &str); 4] = [
    (FEATURE_MODELS_LIST, "the catalog is the one the adapter was built with; it never moves while the process runs"),
    ("session.state", "the state is live; no transcript is replayed and a session does not outlive the process"),
    ("run.replay", "up to 65536 events across the session's runs are retained in process memory"),
    ("content.image", "an image is reported only as part of a tool's result; image parts in a submitted message are dropped"),
];

pub(crate) type Execute = Arc<dyn Fn(&ToolCall, &Cancel) -> ToolResult + Send + Sync>;

#[derive(Clone)]
pub struct Adapter {
    pub(crate) agent: Config,
    pub(crate) execute: Execute,
    pub(crate) runtime: Runtime,
    pub(crate) store: Option<Arc<ArtifactStore>>,
    models: Vec<Model>,
    workspace_root: String,
    permission_mode: PermissionMode,
    permission_store: Option<PathBuf>,
    pub(crate) session_store: Option<saved::Store>,
    reach: Reach,
}

impl Adapter {
    pub fn new(
        agent: Config,
        execute: impl Fn(&ToolCall, &Cancel) -> ToolResult + Send + Sync + 'static,
    ) -> Self {
        Self {
            agent,
            execute: Arc::new(execute),
            runtime: Runtime::default(),
            store: None,
            models: Vec::new(),
            workspace_root: String::new(),
            permission_mode: PermissionMode::default(),
            permission_store: None,
            session_store: None,
            reach: Reach::default(),
        }
    }

    pub fn with_models(mut self, models: Vec<Model>) -> Self {
        self.models = models;
        self
    }

    pub fn with_runtime(mut self, runtime: Runtime) -> Self {
        self.runtime = runtime;
        self
    }

    pub fn with_artifact_store(mut self, store: Arc<ArtifactStore>) -> Self {
        self.store = Some(store);
        self
    }

    pub fn with_workspace_root(mut self, root: impl Into<String>) -> Self {
        self.workspace_root = root.into();
        self
    }

    pub fn with_permission_mode(mut self, mode: PermissionMode) -> Self {
        self.permission_mode = mode;
        self
    }

    pub fn with_permission_store(mut self, store: impl Into<PathBuf>) -> Self {
        self.permission_store = Some(store.into());
        self
    }

    pub fn with_session_store(mut self, store: impl Into<PathBuf>) -> Self {
        self.session_store = Some(saved::Store::new(store.into()));
        self
    }

    pub fn with_source_environment(mut self, allowed: BTreeMap<String, String>) -> Self {
        self.reach.environment = allowed;
        self
    }

    pub fn with_remote_sources(mut self, configured: Vec<ServerConfig>) -> Self {
        self.reach.remotes = configured;
        self
    }

    pub(crate) fn catalog(&self) -> Vec<Model> {
        let own = model_ref(&self.agent.model);
        let listed = self.models.iter().any(|model| model_ref(model) == own);
        let missing = (!listed).then(|| self.agent.model.clone());
        missing.into_iter().chain(self.models.clone()).collect()
    }

    fn system_prompt(&self, workspace_root: &str) -> Option<String> {
        let workspace = match workspace_root {
            "" => None,
            root => Some(format!(
                "Default workspace root: {root}\n\
                 Pass the default workspace root as `workspace_root` to work in the session's \
                 current working directory, or name another directory inside the root to work \
                 there instead; an absolute path is used as written. A `cd` in a `Shell` call \
                 that exits changes the working directory, and its result reports the \
                 directory as a `cwd:` line; a command killed or timed out changes nothing."
            )),
        };
        let parts: Vec<String> = self
            .agent
            .system_prompt
            .clone()
            .into_iter()
            .chain(workspace)
            .collect();
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }
}

const WRITES_BEHIND: &str =
    "the session store has not written what was queued before this reopen; retry once it has";

impl AdapterContract for Adapter {
    fn probe(&self) -> BoxFuture<'_, Descriptor> {
        Box::pin(async { Ok(descriptor(self.session_store.is_some())) })
    }

    fn open(&self, request: OpenRequest) -> BoxFuture<'_, Box<dyn SessionContract>> {
        Box::pin(async move {
            admit(&request, self.session_store.is_some())?;
            let named_id = match request.session_id.as_str() {
                "" if request.reopen => request.native_session_id.as_str(),
                named => named,
            };
            let id: oxap_protocol::SessionId = match named_id {
                "" if request.reopen => return Err(Error::UnknownSession(request.session_id)),
                "" => self.runtime.new_id("session").into(),
                named => named.into(),
            };
            if self.session_store.is_some() && !saved::storable(id.as_str()) {
                return Err(Error::InvalidRequest);
            }
            let saved = match (&self.session_store, request.reopen) {
                (Some(store), true) => {
                    if !store.flush() {
                        return Err(Error::Harness(WRITES_BEHIND.into()));
                    }
                    match saved::load(&store.dir, id.as_str()) {
                        Ok(Some(history)) => Some(history),
                        _ => return Err(Error::UnknownSession(id)),
                    }
                }
                (Some(store), false) if saved::conversation(&store.dir, id.as_str()) => {
                    return Err(Error::InvalidRequest);
                }
                _ => None,
            };
            let mut settings = Settings::opened(&self.agent, &request)?;
            let bound = request.reopen.then_some(request.bound_model_id.as_str());
            let wanted = named(&request, "model").filter(|wanted| !wanted.is_empty());
            let model = match wanted.or(bound.filter(|bound| !bound.is_empty())) {
                Some(wanted) => chosen(&self.catalog(), wanted)?,
                None => self.agent.model.clone(),
            };
            if let Some(policy) = &settings.policy {
                settings.compact_at(policy, &model)?;
            }
            if let (Some(store), false) = (&self.session_store, request.reopen) {
                let at_ms = self.runtime.now_ms();
                let _reopenable_once_it_runs = saved::begin(&store.dir, id.as_str(), &model, at_ms);
            }
            let mut native = self.agent.tools.clone();
            settings.asks_input &= !native.iter().any(|tool| tool.name == input::TOOL);
            native.extend(settings.asks_input.then(input::tool));
            let shell = native.iter().any(|tool| tool.name == "Shell");
            native.extend(shell.then(shell_job_tool));
            let tools = SessionTools::attach(&native, &request, &self.reach)?;
            let foreign: Vec<String> = tools
                .mcp
                .tools()
                .iter()
                .map(|tool| tool.name.clone())
                .collect();
            let waived = tools.provided().map(|tool| tool.name.clone());
            let waived = waived.chain(settings.asks_input.then(|| input::TOOL.into()));
            let waived = waived.collect();
            native.extend(tools.provided().map(provided::tool));
            let root = named(&request, "workspace_root").filter(|root| !root.is_empty());
            let root = root.unwrap_or(&self.workspace_root);
            let mode = named(&request, "permission_mode").and_then(PermissionMode::named);
            let (asks, asked) = unbounded();
            let gate = gate(
                mode.unwrap_or(self.permission_mode),
                root,
                self.permission_store.as_deref(),
                self.agent.gate.clone(),
                asks,
                waived,
            );
            let system_prompt = self.system_prompt(root);
            let agent = Config {
                model,
                system_prompt,
                gate: Some(gate),
                tools: native,
                ..self.agent.clone()
            };
            let agent = carried(agent, root, foreign);
            let responder = request.participant.id;
            let mut session = Session::new(id, responder, agent, settings, tools, asked, self);
            if let Some(history) = saved {
                session = session.reopened(history);
            }
            Ok(Box::new(session) as Box<dyn SessionContract>)
        })
    }

    fn native_reader(&self) -> Option<&dyn NativeReader> {
        self.session_store
            .as_ref()
            .map(|_| self as &dyn NativeReader)
    }

    fn transcript_loader(&self) -> Option<&dyn TranscriptLoader> {
        let store = self.session_store.as_ref();
        store.map(|_| self as &dyn TranscriptLoader)
    }
}

impl TranscriptLoader for Adapter {
    fn transcript_load(&self, request: TranscriptRequest) -> BoxFuture<'_, TranscriptLoadResponse> {
        Box::pin(async move {
            let store = self.session_store.as_ref();
            let store = store.ok_or_else(|| unadvertised(FEATURE_TRANSCRIPT_LOAD))?;
            store.flush();
            let unreadable = |_| Error::Harness("the saved session could not be read".into());
            let items = saved::entries(&store.dir, &request.native_id).map_err(unreadable)?;
            transcript_page(&request, &items)
        })
    }
}

impl NativeReader for Adapter {
    fn native_read(&self, request: NativeReadRequest) -> BoxFuture<'_, Vec<NativeTurn>> {
        Box::pin(async move {
            let turns = self.session_store.as_ref().map(|store| {
                store.flush();
                saved::turns(&store.dir, &request.native_id, request.max_turns)
            });
            Ok(turns.unwrap_or_default())
        })
    }
}

fn chosen(models: &[Model], wanted: &str) -> Result<Model, Error> {
    let by_ref = models.iter().find(|model| model_ref(model) == wanted);
    let found = by_ref.or_else(|| on_wire(models, wanted));
    found
        .cloned()
        .ok_or_else(|| Error::ModelNotFound(wanted.into()))
}

fn on_wire<'a>(models: &'a [Model], wanted: &str) -> Option<&'a Model> {
    let (provider, rest) = wanted.split_once('/')?;
    let (wire, id) = rest.split_once('@')?;
    let named = |model: &&Model| model.provider == provider && model.id == id;
    models
        .iter()
        .filter(named)
        .find(|model| model.wire() == Some(wire))
}

fn named<'a>(request: &'a OpenRequest, setting: &str) -> Option<&'a str> {
    request.metadata.get("oxap")?.get(setting)?.as_str()
}

pub(crate) fn unadvertised(feature: &str) -> Error {
    Error::UnsupportedControl(Box::new(UnsupportedControl::unadvertised(feature)))
}

fn admit(request: &OpenRequest, saves: bool) -> Result<(), Error> {
    if request.participant.id.as_str().is_empty() {
        return Err(Error::InvalidParticipant);
    }
    if request.reopen && !saves {
        return Err(unadvertised(FEATURE_OPEN_REOPEN));
    }
    refuse_unadvertised_settings(request, &descriptor(saves).capabilities)
}

fn run_scoped() -> FeatureSupport {
    FeatureSupport {
        level: SupportLevel::NATIVE,
        scope: "run".into(),
        ..FeatureSupport::default()
    }
}

fn settable(reason: &str) -> FeatureSupport {
    FeatureSupport {
        level: SupportLevel::NATIVE,
        reason: reason.into(),
        modes: vec![MODE_SESSION_OPEN.into(), MODE_SESSION_LIVE.into()],
        ..FeatureSupport::default()
    }
}

pub(crate) fn descriptor(saves: bool) -> Descriptor {
    let reopen = FeatureSupport {
        level: SupportLevel::EMULATED,
        reason: "loads the transcript of a session saved under the session store into a fresh loop; no run is resumed".into(),
        ..FeatureSupport::default()
    };
    let transcript = FeatureSupport {
        level: SupportLevel::NATIVE,
        reason: "reads the session saved under the session store, every message and completed compaction in file order, held or closed; transcript_cursor is a cursor after its newest entry".into(),
        ..FeatureSupport::default()
    };
    let features = NATIVE
        .map(|key| (key, SupportLevel::NATIVE, ""))
        .into_iter()
        .chain(EXPLAINED.map(|(key, reason)| (key, SupportLevel::NATIVE, reason)))
        .chain(DEGRADED.map(|(key, reason)| (key, SupportLevel::DEGRADED, reason)))
        .map(|(key, level, reason)| {
            let support = FeatureSupport {
                level,
                reason: reason.into(),
                ..FeatureSupport::default()
            };
            (key.to_owned(), support)
        })
        .chain([(FEATURE_TOOL_SOURCES_ATTACH.to_owned(), attach_support())])
        .chain([(FEATURE_TOOLS_PROVIDE.to_owned(), provided::support())])
        .chain([(FEATURE_TOOL_SELECTION.to_owned(), run_scoped())])
        .chain([(FEATURE_MODEL_SELECTION.to_owned(), run_scoped())])
        .chain(saves.then(|| (FEATURE_OPEN_REOPEN.to_owned(), reopen)))
        .chain(saves.then(|| (FEATURE_TRANSCRIPT_LOAD.to_owned(), transcript)))
        .chain([(FEATURE_SESSION_REASONING.to_owned(), settable("the agent loop's reasoning level, at open and between runs; minimal, which the loop would run as low, is refused"))])
        .chain([(FEATURE_COMPACTION_POLICY.to_owned(), settable("auto is the loop's own threshold below the model's window, share a percentage of the window, tokens a count, and off never; it takes effect from the next run"))])
        .collect();
    Descriptor {
        capabilities: CapabilityDescriptor {
            endpoint: EndpointDescriptor {
                id: ENDPOINT_ID.into(),
                name: "oxap agent loop".into(),
                version: VERSION.into(),
                adapter: "in-process".into(),
            },
            protocol_versions: vec![VERSION.into()],
            profiles: vec![PROFILE.into()],
            features,
            sources: vec![native_source()],
            limits: Some(CapabilityLimits {
                max_active_runs_per_session: Some(QUEUE_CAPACITY as i64 + 1),
                max_queued_runs_per_session: Some(QUEUE_CAPACITY as i64),
            }),
            ..CapabilityDescriptor::default()
        },
        capability_revision: CAPABILITY_REVISION.into(),
        journal: JournalDescriptor {
            scope: "session".into(),
            persistence: "process_memory".into(),
            replay: SupportLevel::DEGRADED,
            capacity: JOURNAL_CAPACITY,
        },
        max_active_runs_per_session: QUEUE_CAPACITY + 1,
        cancellation_target: "run".into(),
        cancellation_implementation: "agent_loop_cancel".into(),
        ..Descriptor::default()
    }
}
