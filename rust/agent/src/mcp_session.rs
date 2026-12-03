use std::collections::{BTreeMap, HashSet};

use oxap_protocol::{ParticipantId, ToolDefinition, ToolSourceAttachment, ToolSourceDescriptor};
use oxap_provider::Message;
use oxap_tools::mcp::bridge::{AttachmentRefusal, Bridge};
use oxap_tools::mcp::{Error as McpError, ServerConfig};
use serde_json::value::to_raw_value;

use crate::{Cancel, Config, Run};

pub struct McpSession {
    bridge: Bridge,
    sources: Vec<ToolSourceDescriptor>,
    tools: Vec<ToolDefinition>,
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
                    ..ToolDefinition::default()
                })
            })
            .collect::<Result<Vec<_>, serde_json::Error>>()?;
        Ok(Self {
            bridge,
            sources,
            tools,
        })
    }

    pub fn sources(&self) -> &[ToolSourceDescriptor] {
        &self.sources
    }

    pub fn tools(&self) -> &[ToolDefinition] {
        &self.tools
    }

    pub fn start_run(
        &self,
        parent: Cancel,
        mut config: Config,
        prompts: Vec<Message>,
    ) -> Result<Run, McpSessionError> {
        let existing: HashSet<_> = config.tools.iter().map(|tool| tool.name.as_str()).collect();
        if let Some(tool) = self
            .tools
            .iter()
            .find(|tool| existing.contains(tool.name.as_str()))
        {
            return Err(McpSessionError::DuplicateTool {
                name: tool.name.clone(),
                tool_source: tool.source.clone(),
            });
        }
        config.tools.extend(
            self.bridge
                .tools()
                .iter()
                .map(|tool| tool.definition.clone()),
        );
        Ok(Run::start(parent, config, prompts))
    }
}
