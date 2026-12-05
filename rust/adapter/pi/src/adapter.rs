use std::path::Path;
use std::time::{Duration, Instant};

use oxap_adapter::runtime::Runtime;
use oxap_adapter::{
    refuse_unadvertised_settings, refuse_unadvertised_tool_sources, refuse_unadvertised_tools,
    Adapter as AdapterContract, BoxFuture, Descriptor, Error, JournalDescriptor, OpenRequest,
    Session as SessionContract, UnsupportedControl, CONTROL_UNSATISFIABLE,
};
use oxap_protocol::{
    CapabilityDescriptor, CompactionKind, EndpointDescriptor, FeatureSupport, SupportLevel,
    FEATURE_COMPACTION_POLICY, FEATURE_OPEN_REOPEN, PROFILE, VERSION,
};

use crate::process::{Process, ProcessConfig};
use crate::reopen::read_binding;
use crate::session::{off_thread, Session};

pub(crate) const ENDPOINT_ID: &str = "pi.rpc";
const DEFAULT_JOURNAL_CAPACITY: usize = 256;
const START_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub executable: String,
    pub args: Vec<String>,
    pub environment: Option<Vec<String>>,
    pub working_directory: String,
    pub journal_capacity: usize,
}

#[derive(Clone, Debug)]
pub struct Adapter {
    config: Config,
    runtime: Runtime,
}

pub fn pin() -> &'static oxap_harness::Version {
    oxap_harness::current("pi").expect("embedded catalog pins pi")
}

pub(crate) fn capability_revision() -> String {
    format!("{}-session-tools", pin().capability_revision)
}

fn refused(detail: &str) -> Error {
    Error::Harness(format!("pi adapter: {detail}"))
}

impl Adapter {
    pub fn new(mut config: Config) -> Result<Self, Error> {
        for arg in &config.args {
            if arg == "--" {
                return Err(refused(
                    "standalone -- prevents enforced extension disabling",
                ));
            }
            if arg == "--extension" || arg == "-e" || arg.starts_with("--extension=") {
                return Err(refused(
                    "explicit extensions are incompatible with canonical prompt admission",
                ));
            }
        }
        if config.executable.is_empty() {
            return Err(refused("factory or executable is required"));
        }
        if !Path::new(&config.working_directory).is_absolute() {
            return Err(refused("absolute working directory is required"));
        }
        if config.journal_capacity == 0 {
            config.journal_capacity = DEFAULT_JOURNAL_CAPACITY;
        }
        Ok(Self {
            config,
            runtime: Runtime::default(),
        })
    }

    pub fn with_runtime(mut self, runtime: Runtime) -> Self {
        self.runtime = runtime;
        self
    }

    pub fn process_config(&self) -> ProcessConfig {
        let mut args = self.config.args.clone();
        args.push("--no-extensions".to_owned());
        ProcessConfig {
            path: self.config.executable.clone(),
            args,
            dir: self.config.working_directory.clone(),
            env: self.config.environment.clone(),
            ..ProcessConfig::default()
        }
    }

    pub fn admit(&self, request: &OpenRequest) -> Result<(), Error> {
        refuse_unadvertised_tool_sources(request, &[])?;
        refuse_unadvertised_tools(request, &[])?;
        if request.participant.id.as_str().is_empty() {
            return Err(Error::InvalidParticipant);
        }
        if let Some(policy) = &request.compaction_policy {
            if policy.kind != CompactionKind::AUTO && policy.kind != CompactionKind::OFF {
                return Err(Error::UnsupportedControl(Box::new(UnsupportedControl {
                    feature: FEATURE_COMPACTION_POLICY.to_owned(),
                    reason: CONTROL_UNSATISFIABLE,
                    field: "compaction_policy".to_owned(),
                    detail: "Pi switches its own compaction on or off; its threshold lives in a settings file".to_owned(),
                    ..UnsupportedControl::default()
                })));
            }
        }
        if request.reopen {
            read_binding(&request.native_session_id)?;
            return Err(Error::UnsupportedControl(Box::new(
                UnsupportedControl::unadvertised(FEATURE_OPEN_REOPEN),
            )));
        }
        refuse_unadvertised_settings(request, &self.describe().capabilities)
    }

    pub fn describe(&self) -> Descriptor {
        let features = [
            "protocol.initialize",
            "capabilities",
            "session.open",
            "session.state",
            "session.message.submit",
            "session.message.delivery.auto",
        ]
        .into_iter()
        .map(|key| (key, SupportLevel::EMULATED))
        .chain([
            ("run.streaming", SupportLevel::NATIVE),
            ("action.tools", SupportLevel::DEGRADED),
        ])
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
                    name: "Pi RPC Adapter".into(),
                    version: pin().endpoint_version.clone(),
                    adapter: "pi-rpc-stdio".into(),
                },
                protocol_versions: vec![VERSION.into()],
                profiles: vec![PROFILE.into()],
                features,
                ..CapabilityDescriptor::default()
            },
            capability_revision: capability_revision(),
            max_active_runs_per_session: 1,
            journal: JournalDescriptor {
                scope: "session".into(),
                persistence: "process_memory".into(),
                replay: SupportLevel::UNAVAILABLE,
                capacity: self.config.journal_capacity,
            },
            ..Descriptor::default()
        }
    }
}

impl AdapterContract for Adapter {
    fn probe(&self) -> BoxFuture<'_, Descriptor> {
        Box::pin(async { Ok(self.describe()) })
    }

    fn open(&self, request: OpenRequest) -> BoxFuture<'_, Box<dyn SessionContract>> {
        Box::pin(async move {
            self.admit(&request)?;
            let config = self.process_config();
            let runtime = self.runtime.clone();
            off_thread(move || {
                let (process, initial) =
                    Process::start(&config, Some(Instant::now() + START_TIMEOUT))
                        .map_err(Error::harness)?;
                Session::open(process, initial, request.session_id, &runtime)
                    .map(|session| Box::new(session) as Box<dyn SessionContract>)
            })
            .await
        })
    }
}
