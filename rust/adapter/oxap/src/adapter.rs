use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use crossbeam_channel::unbounded;
use oxap_adapter::runtime::Runtime;
use oxap_adapter::{
    refuse_unadvertised_settings, refuse_unadvertised_tools, Adapter as AdapterContract, BoxFuture,
    Descriptor, Error, JournalDescriptor, OpenRequest, Session as SessionContract,
    UnsupportedControl,
};
use oxap_agent::{Cancel, Config};
use oxap_protocol::{
    CapabilityDescriptor, CapabilityLimits, EndpointDescriptor, FeatureSupport, SupportLevel,
    FEATURE_DELIVERY_QUEUE, FEATURE_DELIVERY_STEER, FEATURE_OPEN_REOPEN, FEATURE_TOOLS_LIST,
    FEATURE_TOOL_SELECTION, FEATURE_TOOL_SOURCES_ATTACH, PROFILE, VERSION,
};
use oxap_provider::{ToolCall, ToolResult};
use oxap_tools::mcp::ServerConfig;

use crate::permission::{gate, FEATURE_PERMISSIONS};
use crate::session::Session;
use crate::tools::{attach_support, native_source, Reach, SessionTools};
use crate::{PermissionMode, CAPABILITY_REVISION, ENDPOINT_ID};

pub(crate) const JOURNAL_CAPACITY: usize = 1 << 16;
pub(crate) const QUEUE_CAPACITY: usize = 8;

const NATIVE: [&str; 12] = [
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
];

const EXPLAINED: [(&str, &str); 3] = [
    ("run.cancel", "cancelling a run leaves its session open"),
    (FEATURE_DELIVERY_STEER, "guidance joins the running loop after its current tool result or turn; guidance still waiting when the run ends is dropped"),
    (FEATURE_PERMISSIONS, "ask mode waits for the declared responder, and approve_always or reject_always settles a call that names a path or a command for the rest of the session; bypass mode skips prompts"),
];

const DEGRADED: [(&str, &str); 3] = [
    ("session.state", "the state is live; no transcript is replayed and a session does not outlive the process"),
    ("run.replay", "up to 65536 events across the session's runs are retained in process memory"),
    ("content.image", "an image is reported only as part of a tool's result; image parts in a submitted message are dropped"),
];

pub(crate) type Execute = Arc<dyn Fn(&ToolCall, &Cancel) -> ToolResult + Send + Sync>;

#[derive(Clone)]
pub struct Adapter {
    agent: Config,
    execute: Execute,
    runtime: Runtime,
    workspace_root: String,
    permission_mode: PermissionMode,
    permission_store: Option<PathBuf>,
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
            workspace_root: String::new(),
            permission_mode: PermissionMode::default(),
            permission_store: None,
            reach: Reach::default(),
        }
    }

    pub fn with_runtime(mut self, runtime: Runtime) -> Self {
        self.runtime = runtime;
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

    pub fn with_source_environment(mut self, allowed: BTreeMap<String, String>) -> Self {
        self.reach.environment = allowed;
        self
    }

    pub fn with_remote_sources(mut self, configured: Vec<ServerConfig>) -> Self {
        self.reach.remotes = configured;
        self
    }

    fn system_prompt(&self, workspace_root: &str) -> Option<String> {
        let workspace = match workspace_root {
            "" => None,
            root => Some(format!(
                "Default workspace root: {root}\n\
                 Pass the default workspace root as `workspace_root`, or name another directory \
                 inside the root to work there instead; an absolute path is used as written. A \
                 `cd` inside a command does not persist: every call starts in the directory it \
                 names."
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

impl AdapterContract for Adapter {
    fn probe(&self) -> BoxFuture<'_, Descriptor> {
        Box::pin(async { Ok(descriptor()) })
    }

    fn open(&self, request: OpenRequest) -> BoxFuture<'_, Box<dyn SessionContract>> {
        Box::pin(async move {
            admit(&request)?;
            let tools =
                SessionTools::attach(&self.agent.tools, &request.tool_sources, &self.reach)?;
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
            );
            let system_prompt = self.system_prompt(root);
            let id = match request.session_id.as_str() {
                "" => self.runtime.new_id("session").into(),
                _ => request.session_id,
            };
            let agent = Config {
                system_prompt,
                gate: Some(gate),
                ..self.agent.clone()
            };
            let session = Session::new(
                id,
                request.participant.id,
                agent,
                tools,
                asked,
                self.execute.clone(),
                self.runtime.clone(),
            );
            Ok(Box::new(session) as Box<dyn SessionContract>)
        })
    }
}

fn named<'a>(request: &'a OpenRequest, setting: &str) -> Option<&'a str> {
    request.metadata.get("oxap")?.get(setting)?.as_str()
}

pub(crate) fn unadvertised(feature: &str) -> Error {
    Error::UnsupportedControl(Box::new(UnsupportedControl::unadvertised(feature)))
}

fn admit(request: &OpenRequest) -> Result<(), Error> {
    if request.participant.id.as_str().is_empty() {
        return Err(Error::InvalidParticipant);
    }
    if request.reopen {
        return Err(unadvertised(FEATURE_OPEN_REOPEN));
    }
    refuse_unadvertised_tools(request, &[])?;
    refuse_unadvertised_settings(request, &descriptor().capabilities)
}

fn run_scoped() -> FeatureSupport {
    FeatureSupport {
        level: SupportLevel::NATIVE,
        scope: "run".into(),
        ..FeatureSupport::default()
    }
}

fn descriptor() -> Descriptor {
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
        .chain([(FEATURE_TOOL_SELECTION.to_owned(), run_scoped())])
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
