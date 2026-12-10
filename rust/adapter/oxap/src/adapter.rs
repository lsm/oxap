use std::sync::Arc;

use oxap_adapter::runtime::Runtime;
use oxap_adapter::{
    refuse_unadvertised_settings, refuse_unadvertised_tool_sources, refuse_unadvertised_tools,
    Adapter as AdapterContract, BoxFuture, Descriptor, Error, JournalDescriptor, OpenRequest,
    Session as SessionContract, UnsupportedControl,
};
use oxap_agent::Config;
use oxap_protocol::{
    CapabilityDescriptor, CapabilityLimits, EndpointDescriptor, FeatureSupport, SupportLevel,
    ToolSourceDescriptor, FEATURE_OPEN_REOPEN, PROFILE, VERSION,
};
use oxap_provider::{ToolCall, ToolResult};

use crate::session::Session;
use crate::{CAPABILITY_REVISION, ENDPOINT_ID, NATIVE_SOURCE};

pub(crate) const JOURNAL_CAPACITY: usize = 1 << 16;

const NATIVE: [&str; 10] = [
    "protocol.initialize",
    "capabilities",
    "session.open",
    "session.message.submit",
    "session.message.delivery.auto",
    "run.streaming",
    "run.status",
    "content.reasoning",
    "action.tools",
    "action.tools.execute",
];

const DEGRADED: [(&str, &str); 2] = [
    ("session.state", "the state is live; no transcript is replayed and a session does not outlive the process"),
    ("content.image", "an image is reported only as part of a tool's result; image parts in a submitted message are dropped"),
];

pub(crate) type Execute = Arc<dyn Fn(&ToolCall) -> ToolResult + Send + Sync>;

#[derive(Clone)]
pub struct Adapter {
    agent: Config,
    execute: Execute,
    runtime: Runtime,
}

impl Adapter {
    pub fn new(
        agent: Config,
        execute: impl Fn(&ToolCall) -> ToolResult + Send + Sync + 'static,
    ) -> Self {
        Self {
            agent,
            execute: Arc::new(execute),
            runtime: Runtime::default(),
        }
    }
}

impl AdapterContract for Adapter {
    fn probe(&self) -> BoxFuture<'_, Descriptor> {
        Box::pin(async { Ok(descriptor()) })
    }

    fn open(&self, request: OpenRequest) -> BoxFuture<'_, Box<dyn SessionContract>> {
        Box::pin(async move {
            admit(&request)?;
            let id = match request.session_id.as_str() {
                "" => self.runtime.new_id("session").into(),
                _ => request.session_id,
            };
            let (agent, execute) = (self.agent.clone(), self.execute.clone());
            let session = Session::new(id, agent, execute, self.runtime.clone());
            Ok(Box::new(session) as Box<dyn SessionContract>)
        })
    }
}

pub(crate) fn unadvertised(feature: &str) -> Error {
    Error::UnsupportedControl(Box::new(UnsupportedControl::unadvertised(feature)))
}

pub(crate) fn native_source() -> ToolSourceDescriptor {
    ToolSourceDescriptor {
        id: NATIVE_SOURCE.into(),
        kind: "native".into(),
        display_name: NATIVE_SOURCE.into(),
        ..ToolSourceDescriptor::default()
    }
}

fn admit(request: &OpenRequest) -> Result<(), Error> {
    if request.participant.id.as_str().is_empty() {
        return Err(Error::InvalidParticipant);
    }
    if request.reopen {
        return Err(unadvertised(FEATURE_OPEN_REOPEN));
    }
    refuse_unadvertised_tool_sources(request, &[])?;
    refuse_unadvertised_tools(request, &[])?;
    refuse_unadvertised_settings(request, &descriptor().capabilities)
}

fn descriptor() -> Descriptor {
    let features = NATIVE
        .map(|key| (key, SupportLevel::NATIVE, ""))
        .into_iter()
        .chain(DEGRADED.map(|(key, reason)| (key, SupportLevel::DEGRADED, reason)))
        .map(|(key, level, reason)| {
            let support = FeatureSupport {
                level,
                reason: reason.into(),
                ..FeatureSupport::default()
            };
            (key.to_owned(), support)
        })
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
                max_active_runs_per_session: Some(1),
                ..CapabilityLimits::default()
            }),
            ..CapabilityDescriptor::default()
        },
        capability_revision: CAPABILITY_REVISION.into(),
        journal: JournalDescriptor {
            scope: "session".into(),
            persistence: "process_memory".into(),
            replay: SupportLevel::UNAVAILABLE,
            capacity: JOURNAL_CAPACITY,
        },
        max_active_runs_per_session: 1,
        ..Descriptor::default()
    }
}
