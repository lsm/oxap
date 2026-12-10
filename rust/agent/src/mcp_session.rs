use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::time::Duration;

use oxap_protocol::{ParticipantId, ToolDefinition, ToolSourceAttachment, ToolSourceDescriptor};
use oxap_provider::{Message, Tool, ToolCall, ToolResult};
use oxap_tools::mcp::bridge::{AttachmentRefusal, Bridge};
use oxap_tools::mcp::{Error as McpError, ServerConfig};
use oxap_tools::permission::Operation;
use serde_json::value::to_raw_value;

use crate::{Cancel, Config, Gate, Run};

pub struct McpSession {
    dispatch: Arc<McpDispatch>,
    sources: Vec<ToolSourceDescriptor>,
    tools: Vec<ToolDefinition>,
    model_tools: Vec<Tool>,
}

#[derive(Debug, thiserror::Error)]
pub enum McpSessionError {
    #[error(transparent)]
    Attachment(#[from] AttachmentRefusal),
    #[error("MCP discovery failed: {0}")]
    Discovery(#[source] McpError),
    #[error("could not serialize an MCP tool schema: {0}")]
    Schema(#[from] serde_json::Error),
    #[error("MCP tool {name:?} from source {tool_source:?} conflicts with an existing tool")]
    DuplicateTool { name: String, tool_source: String },
}

impl McpSession {
    pub fn open(
        attachments: &[ToolSourceAttachment],
        allowed_environment: &BTreeMap<String, String>,
        configured_remotes: &[ServerConfig],
        execution_owner: ParticipantId,
    ) -> Result<Self, McpSessionError> {
        let (mut bridge, sources) =
            Bridge::from_attachments(attachments, allowed_environment, configured_remotes)?;
        bridge.discover().map_err(McpSessionError::Discovery)?;
        let tools = bridge
            .tools()
            .iter()
            .map(|tool| {
                Ok(ToolDefinition {
                    name: tool.definition.name.clone(),
                    description: tool.definition.description.clone(),
                    input_schema: Some(to_raw_value(&tool.definition.parameters)?),
                    execution_owner: execution_owner.clone(),
                    source: sources[tool.server].id.clone(),
                    annotations: BTreeMap::from([("title".into(), to_raw_value(&tool.label)?)]),
                    ..ToolDefinition::default()
                })
            })
            .collect::<Result<Vec<_>, serde_json::Error>>()?;
        let model_tools = bridge
            .tools()
            .iter()
            .map(|tool| tool.definition.clone())
            .collect();
        let operations = bridge
            .tools()
            .iter()
            .map(|tool| (tool.definition.name.clone(), tool.operation))
            .collect();
        Ok(Self {
            dispatch: Arc::new(McpDispatch {
                bridge: Mutex::new(Some(bridge)),
                operations,
                closed: Cancel::new(),
            }),
            sources,
            tools,
            model_tools,
        })
    }

    pub fn sources(&self) -> &[ToolSourceDescriptor] {
        &self.sources
    }

    pub fn tools(&self) -> &[ToolDefinition] {
        &self.tools
    }

    pub fn refuse_duplicates(&self, native: &[Tool]) -> Result<(), McpSessionError> {
        let existing: HashSet<_> = native.iter().map(|tool| tool.name.as_str()).collect();
        let duplicate = |tool: &&ToolDefinition| existing.contains(tool.name.as_str());
        match self.tools.iter().find(duplicate) {
            Some(tool) => Err(McpSessionError::DuplicateTool {
                name: tool.name.clone(),
                tool_source: tool.source.clone(),
            }),
            None => Ok(()),
        }
    }

    pub fn close(&self) {
        self.dispatch.closed.cancel();
        let bridge = self.dispatch.bridge.lock();
        let bridge = bridge.unwrap_or_else(PoisonError::into_inner).take();
        drop(bridge);
    }

    pub fn start_run(
        &self,
        parent: Cancel,
        config: Config,
        prompts: Vec<Message>,
    ) -> Result<Run, McpSessionError> {
        self.start_run_offering(parent, config, prompts, |_| true)
    }

    pub fn start_run_offering(
        &self,
        parent: Cancel,
        mut config: Config,
        prompts: Vec<Message>,
        offered: impl Fn(&str) -> bool,
    ) -> Result<Run, McpSessionError> {
        self.refuse_duplicates(&config.tools)?;
        if self.model_tools.is_empty() {
            return Ok(Run::start(parent, config, prompts));
        }
        let model_tools = self.model_tools.iter().filter(|tool| offered(&tool.name));
        config.tools.extend(model_tools.cloned());
        config.gate = Some(Arc::new(McpGate {
            dispatch: Arc::clone(&self.dispatch),
            gate: config.gate.take(),
        }));
        Ok(Run::start_with_dispatch(
            parent,
            config,
            prompts,
            Some(Arc::clone(&self.dispatch)),
        ))
    }
}

impl Drop for McpSession {
    fn drop(&mut self) {
        self.close();
    }
}

pub(crate) struct McpDispatch {
    bridge: Mutex<Option<Bridge>>,
    operations: HashMap<String, Operation>,
    closed: Cancel,
}

impl McpDispatch {
    pub(crate) fn handles(&self, name: &str) -> bool {
        self.operations.contains_key(name)
    }

    pub(crate) fn call(&self, call: &ToolCall, run: &Cancel) -> Result<ToolResult, String> {
        let cancelled = || run.is_cancelled() || self.closed.is_cancelled();
        let done = run.done();
        while !cancelled() {
            match self.bridge.try_lock() {
                Ok(mut bridge) => {
                    if let Some(bridge) = bridge.as_mut() {
                        return bridge
                            .call(call, &cancelled)
                            .map_err(|error| error.to_string());
                    }
                    break;
                }
                Err(TryLockError::WouldBlock) => {
                    let _ = done.recv_timeout(Duration::from_millis(10));
                }
                Err(TryLockError::Poisoned(error)) => {
                    return Err(error.to_string());
                }
            }
        }
        Err("the MCP session is closed".into())
    }
}

struct McpGate {
    dispatch: Arc<McpDispatch>,
    gate: Option<Arc<dyn Gate>>,
}

impl Gate for McpGate {
    fn approves(&self, call: &ToolCall) -> bool {
        match self.dispatch.operations.get(&call.name) {
            Some(&operation) => self
                .gate
                .as_ref()
                .is_some_and(|gate| gate.approves_operation(call, operation)),
            None => self.gate.as_ref().is_none_or(|gate| gate.approves(call)),
        }
    }
}
