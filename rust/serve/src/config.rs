use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use oxap_adapter::runtime::Runtime;
use oxap_protocol::ToolSourceAttachment;
use serde_json::Value;

use crate::native;
use crate::provider::Served;
use crate::{Registry, RegistryError, RegistryOptions};

const ADAPTER_MEMBERS: [&str; 18] = [
    "type",
    "executable",
    "args",
    "environment",
    "working_directory",
    "model",
    "journal_capacity",
    "allowed_tools",
    "unrestricted_tools",
    "approval_policy",
    "sandbox",
    "provider",
    "max_tokens",
    "agent_config",
    "system_prompt",
    "endpoint",
    "agent",
    "any_directory",
];

const TOOL_SOURCE_MEMBERS: [&str; 7] = [
    "kind",
    "display_name",
    "protocol",
    "endpoint",
    "command",
    "args",
    "environment",
];

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("serve: read config: {0}")]
    Read(#[from] std::io::Error),
    #[error("serve: parse config {path}: {reason}")]
    Parse { path: String, reason: String },
    #[error("serve: adapter {name:?}: {reason}")]
    Adapter { name: String, reason: String },
    #[error("serve: tool source {id:?}: {reason}")]
    ToolSource { id: String, reason: String },
    #[error(transparent)]
    Registry(#[from] RegistryError),
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct AdapterEntry {
    #[serde(rename = "type")]
    kind: String,
    executable: String,
    args: Vec<String>,
    environment: Vec<String>,
    working_directory: String,
    journal_capacity: i64,
    any_directory: bool,
    provider: String,
    model: String,
    max_tokens: Option<i64>,
    approval_policy: String,
    sandbox: String,
    endpoint: String,
    agent: String,
    allowed_tools: Option<Vec<String>>,
    unrestricted_tools: bool,
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct ToolSourceEntry {
    kind: String,
    display_name: String,
    protocol: String,
    endpoint: String,
    command: String,
    args: Vec<String>,
    environment: Vec<String>,
}

impl Registry {
    pub fn load(
        path: &Path,
        environ: impl Fn(&str) -> Option<String>,
    ) -> Result<Self, ConfigError> {
        Self::load_with(path, environ, RegistryOptions::default())
    }

    pub fn load_with(
        path: &Path,
        environ: impl Fn(&str) -> Option<String>,
        options: RegistryOptions,
    ) -> Result<Self, ConfigError> {
        Self::load_registry(path, environ, options, false)
    }

    pub fn load_registry(
        path: &Path,
        environ: impl Fn(&str) -> Option<String>,
        options: RegistryOptions,
        raw: bool,
    ) -> Result<Self, ConfigError> {
        let top = document(path)?;
        if let Some(name) = top
            .keys()
            .find(|name| *name != "adapters" && *name != "tool_sources")
        {
            let reason = format!("config: the file: unknown field {name:?}");
            return Err(parse_error(path, reason));
        }
        Self::build(path, &top, environ, options, raw, None)
    }

    pub(crate) fn build(
        path: &Path,
        top: &BTreeMap<String, Value>,
        environ: impl Fn(&str) -> Option<String>,
        options: RegistryOptions,
        raw: bool,
        models: Option<&dyn Fn() -> Arc<Served>>,
    ) -> Result<Self, ConfigError> {
        let runtime = match options.ids.clone() {
            Some(ids) => Runtime::default().with_ids(move |kind| ids.new_id(kind)),
            None => Runtime::default(),
        };
        let parse = |reason: String| parse_error(path, reason);
        let served = OnceCell::new();
        let mut registry = Registry::new();
        for (name, value) in members(top, "adapters", &ADAPTER_MEMBERS, "adapter").map_err(parse)? {
            let entry: AdapterEntry =
                serde_json::from_value(value).map_err(|err| parse(err.to_string()))?;
            if entry.journal_capacity < 0 {
                return Err(parse(format!(
                    "config: adapter {name:?}: journal_capacity {} is negative; 0 keeps the default",
                    entry.journal_capacity
                )));
            }
            let refuse = |reason: String| ConfigError::Adapter {
                name: name.clone(),
                reason,
            };
            let environment = resolve_environment(&entry.environment, &environ).map_err(refuse)?;
            if entry.any_directory {
                return Err(refuse(
                    "any_directory is not served by the Rust hub yet".into(),
                ));
            }
            let kind = if entry.kind.is_empty() {
                name.clone()
            } else {
                entry.kind.clone()
            };
            let built: Arc<dyn oxap_adapter::Adapter> = match kind.as_str() {
                "memory" => Arc::new(options.memory(entry.journal_capacity as usize, raw)),
                "acp" => {
                    if entry.journal_capacity != 0 {
                        return Err(refuse(
                            "nonzero journal_capacity is not supported by the Rust ACP adapter"
                                .into(),
                        ));
                    }
                    Arc::new(
                        oxap_adapter_acp::Adapter::new(oxap_adapter_acp::Config {
                            process: oxap_adapter_acp::process::ProcessConfig {
                                path: entry.executable,
                                args: entry.args,
                                dir: entry.working_directory.clone(),
                                env: Some(environment),
                                ..Default::default()
                            },
                            runtime: Some(runtime.clone()),
                            ..Default::default()
                        })
                        .map_err(|err| refuse(err.to_string()))?,
                    )
                }
                "deepseek" => Arc::new(
                    oxap_adapter_deepseek::adapter::Adapter::new(
                        oxap_adapter_deepseek::adapter::Config {
                            process: oxap_adapter_deepseek::process::ProcessConfig {
                                path: entry.executable,
                                args: entry.args,
                                dir: entry.working_directory.clone(),
                                env: Some(environment),
                                ..Default::default()
                            },
                            provider: entry.provider,
                            model: entry.model,
                            max_tokens: entry.max_tokens,
                            journal_capacity: entry.journal_capacity as usize,
                            runtime: runtime.clone(),
                            ..Default::default()
                        },
                    )
                    .map_err(|err| refuse(err.to_string()))?,
                ),
                "codex" => {
                    if !entry.endpoint.is_empty() {
                        return Err(refuse(
                            "a codex \"endpoint\" relays to Codex's shared app-server, which only oxap serves"
                                .into(),
                        ));
                    }
                    Arc::new(
                        oxap_adapter_codex_appserver::adapter::Adapter::new(
                            oxap_adapter_codex_appserver::adapter::Config {
                                process: oxap_adapter_codex_appserver::process::ProcessConfig {
                                    path: entry.executable,
                                    args: entry.args,
                                    dir: entry.working_directory.clone(),
                                    env: Some(environment),
                                    ..Default::default()
                                },
                                model: entry.model,
                                approval_policy: entry.approval_policy,
                                sandbox: entry.sandbox,
                                journal_capacity: entry.journal_capacity as usize,
                                runtime: runtime.clone(),
                                ..Default::default()
                            },
                        )
                        .map_err(|err| refuse(err.to_string()))?,
                    )
                }
                "copilot" => Arc::new(
                    oxap_adapter_copilot::adapter::Adapter::new(
                        oxap_adapter_copilot::adapter::Config {
                            executable: entry.executable,
                            args: entry.args,
                            environment,
                            working_directory: entry.working_directory.clone(),
                            model: entry.model,
                            journal_capacity: entry.journal_capacity as usize,
                            ids: options.ids.clone(),
                            ..Default::default()
                        },
                    )
                    .map_err(|err| refuse(err.to_string()))?,
                ),
                "hermes" => {
                    if entry.executable.is_empty() {
                        return Err(refuse(
                            "hermes adapter: factory or executable is required".into(),
                        ));
                    }
                    Arc::new(
                        oxap_adapter_hermes::Adapter::new(
                            oxap_adapter_hermes::process::ProcessConfig {
                                path: entry.executable,
                                args: entry.args,
                                dir: entry.working_directory.clone(),
                                env: Some(environment),
                                ..Default::default()
                            },
                            entry.model,
                        )
                        .with_journal_capacity(entry.journal_capacity as usize)
                        .with_runtime(runtime.clone()),
                    )
                }
                "claude" => {
                    if entry.executable.is_empty() {
                        return Err(refuse(
                            "claude adapter: factory or executable is required".into(),
                        ));
                    }
                    if !entry.args.is_empty() {
                        return Err(refuse(
                            "\"args\" is not supported by the Rust Claude adapter".into(),
                        ));
                    }
                    let tools = claude_tool_posture(entry.allowed_tools, entry.unrestricted_tools)
                        .map_err(refuse)?;
                    let present = |value: String| (!value.is_empty()).then_some(value);
                    Arc::new(
                        oxap_adapter_claude::Adapter::new(oxap_adapter_claude::Config {
                            executable: Some(entry.executable),
                            model: present(entry.model),
                            tools,
                            environment,
                            working_directory: present(entry.working_directory.clone()),
                            journal_capacity: entry.journal_capacity as usize,
                            ..Default::default()
                        })
                        .map_err(|err| refuse(err.to_string()))?
                        .with_runtime(runtime.clone()),
                    )
                }
                "pi" => Arc::new(
                    oxap_adapter_pi::adapter::Adapter::new(oxap_adapter_pi::adapter::Config {
                        executable: entry.executable,
                        args: entry.args,
                        working_directory: entry.working_directory.clone(),
                        environment: Some(environment),
                        journal_capacity: entry.journal_capacity as usize,
                    })
                    .map_err(|err| refuse(err.to_string()))?
                    .with_runtime(runtime.clone()),
                ),
                "opencode" => {
                    if entry.endpoint.is_empty() {
                        return Err(refuse(
                            "the Rust OpenCode adapter requires an \"endpoint\" for a running server"
                                .into(),
                        ));
                    }
                    if !entry.executable.is_empty() {
                        return Err(refuse(
                            "an OpenCode entry cannot name both \"endpoint\" and \"executable\""
                                .into(),
                        ));
                    }
                    if entry.journal_capacity != 0 {
                        return Err(refuse(
                            "nonzero journal_capacity is not supported by the Rust OpenCode adapter"
                                .into(),
                        ));
                    }
                    Arc::new(
                        oxap_adapter_opencode::adapter::Adapter::new(
                            oxap_adapter_opencode::adapter::Config {
                                endpoint: entry.endpoint,
                                agent: entry.agent,
                                options: oxap_adapter_opencode::client::Options {
                                    username: "opencode".into(),
                                    password: opencode_password(&environment),
                                    ..Default::default()
                                },
                                ..Default::default()
                            },
                        )
                        .map_err(|err| refuse(err.to_string()))?
                        .with_runtime(runtime.clone()),
                    )
                }
                "oxap" => {
                    let models = models.ok_or_else(|| {
                        refuse("type \"oxap\" is served only from a service document".into())
                    })?;
                    if entry.model.is_empty() {
                        return Err(refuse("unavailable: name a model, provider/api@model; the Rust server reads no saved default".into()));
                    }
                    native::adapter(
                        served.get_or_init(models),
                        &entry.model,
                        &environment,
                        top.get("tool_sources"),
                        environ("HOME"),
                        runtime.clone(),
                    )
                    .map_err(refuse)?
                }
                other => return Err(refuse(format!("unknown type {other:?}"))),
            };
            registry.register(&name, built)?;
            registry.set_working_directory(&name, &entry.working_directory);
        }
        for (id, value) in
            members(top, "tool_sources", &TOOL_SOURCE_MEMBERS, "tool source").map_err(parse)?
        {
            let entry: ToolSourceEntry =
                serde_json::from_value(value).map_err(|err| parse(err.to_string()))?;
            let refuse = |reason: String| ConfigError::ToolSource {
                id: id.clone(),
                reason,
            };
            for name in &entry.environment {
                let (name, literal) = match name.split_once('=') {
                    Some((name, _)) => (name, true),
                    None => (name.as_str(), false),
                };
                if !literal && !name.is_empty() && environ(name).is_none() {
                    return Err(refuse(format!(
                        "environment variable {name:?} is not set; export it or write {name}=<value>"
                    )));
                }
            }
            let environment = resolve_environment(&entry.environment, &environ).map_err(refuse)?;
            registry.register_tool_source(
                &id,
                ToolSourceAttachment {
                    id: id.as_str().into(),
                    kind: entry.kind.as_str().into(),
                    display_name: entry.display_name,
                    protocol: entry.protocol,
                    endpoint: entry.endpoint,
                    command: entry.command,
                    args: entry.args,
                    environment,
                    credential_ref: None,
                },
            )?;
        }
        Ok(registry)
    }
}

pub(crate) fn parse_error(path: &Path, reason: String) -> ConfigError {
    ConfigError::Parse {
        path: path.display().to_string(),
        reason,
    }
}

pub(crate) fn document(path: &Path) -> Result<BTreeMap<String, Value>, ConfigError> {
    let data = std::fs::read_to_string(path)?;
    let parse = |reason: String| parse_error(path, reason);
    if oxap_validation::duplicate_key(&data).is_some() {
        return Err(parse("config: not one JSON object: DuplicateField".into()));
    }
    match serde_json::from_str(&data).map_err(|err| parse(err.to_string()))? {
        Value::Null => Ok(BTreeMap::new()),
        document => serde_json::from_value(document).map_err(|err| parse(err.to_string())),
    }
}

fn members(
    top: &BTreeMap<String, Value>,
    key: &str,
    allowed: &[&str],
    what: &str,
) -> Result<Vec<(String, Value)>, String> {
    let Some(raw) = top.get(key).filter(|raw| !raw.is_null()) else {
        return Ok(Vec::new());
    };
    let entries: BTreeMap<String, Value> =
        serde_json::from_value(raw.clone()).map_err(|err| err.to_string())?;
    let mut found = Vec::new();
    for (name, value) in entries {
        let mut fields = match value {
            Value::Null => serde_json::Map::new(),
            Value::Object(fields) => fields,
            _ => return Err(format!("config: {what} {name:?} is not an object")),
        };
        if let Some(unknown) = fields
            .keys()
            .find(|field| !allowed.contains(&field.as_str()))
        {
            return Err(format!(
                "config: {what} {name:?}: unknown field {unknown:?}"
            ));
        }
        fields.retain(|_, field| !field.is_null());
        found.push((name, Value::Object(fields)));
    }
    Ok(found)
}

fn claude_tool_posture(
    allowed: Option<Vec<String>>,
    unrestricted: bool,
) -> Result<oxap_adapter_claude::ToolPosture, String> {
    match allowed {
        Some(allowed) if unrestricted && !allowed.is_empty() => {
            Err("set either \"allowed_tools\" or \"unrestricted_tools\", not both".into())
        }
        _ if unrestricted => Ok(oxap_adapter_claude::ToolPosture::Unrestricted),
        Some(allowed) if allowed.iter().any(String::is_empty) => {
            Err("\"allowed_tools\" names an empty tool".into())
        }
        Some(allowed) if !allowed.is_empty() => Ok(oxap_adapter_claude::ToolPosture::Allow(allowed)),
        Some(_) => Err("\"allowed_tools\" names no tool; name at least one, or set \"unrestricted_tools\": true to give it the harness default".into()),
        None => Err("state its tool posture: set \"allowed_tools\" to the tools the child may use, or \"unrestricted_tools\": true to give it the harness default".into()),
    }
}

fn resolve_environment(
    entries: &[String],
    environ: &impl Fn(&str) -> Option<String>,
) -> Result<Vec<String>, String> {
    let mut resolved = Vec::new();
    for entry in entries {
        let (name, literal) = match entry.split_once('=') {
            Some((name, _)) => (name, true),
            None => (entry.as_str(), false),
        };
        if name.is_empty() {
            return Err("environment entry has no variable name".into());
        }
        if literal {
            resolved.push(entry.clone());
        } else if let Some(value) = environ(name) {
            resolved.push(format!("{name}={value}"));
        }
    }
    Ok(resolved)
}

fn opencode_password(environment: &[String]) -> String {
    ["OPENCODE_PASSWORD=", "OPENCODE_SERVER_PASSWORD="]
        .into_iter()
        .find_map(|prefix| {
            environment
                .iter()
                .rev()
                .find_map(|entry| entry.strip_prefix(prefix))
        })
        .unwrap_or_default()
        .to_owned()
}
