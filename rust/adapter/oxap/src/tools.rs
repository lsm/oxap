use std::collections::BTreeMap;
use std::sync::Arc;

use oxap_adapter::{Error, OpenRequest, UnsupportedControl, CONTROL_UNSATISFIABLE};
use oxap_agent::{McpSession, McpSessionError};
use oxap_protocol::{
    FeatureSupport, SupportLevel, ToolDefinition, ToolSourceDescriptor,
    FEATURE_TOOL_SOURCES_ATTACH, LIMIT_TRANSPORTS, MODE_REMOTE, MODE_SESSION_OPEN,
    TOOL_SOURCE_PROCESS, TOOL_SOURCE_REMOTE,
};
use oxap_provider::Tool;
use oxap_tools::mcp::ServerConfig;

use crate::projection::raw;
use crate::provided;
use crate::{ENDPOINT_ID, NATIVE_SOURCE};

#[derive(Clone, Default)]
pub(crate) struct Reach {
    pub(crate) environment: BTreeMap<String, String>,
    pub(crate) remotes: Vec<ServerConfig>,
}

pub(crate) struct SessionTools {
    pub(crate) mcp: McpSession,
    pub(crate) catalog: Arc<[ToolDefinition]>,
    pub(crate) provided: Arc<[ToolDefinition]>,
    pub(crate) sources: Vec<ToolSourceDescriptor>,
}

impl SessionTools {
    pub(crate) fn attach(
        native: &[Tool],
        request: &OpenRequest,
        reach: &Reach,
    ) -> Result<Self, Error> {
        let mcp = McpSession::open(
            &request.tool_sources,
            &reach.environment,
            &reach.remotes,
            ENDPOINT_ID.into(),
        )
        .map_err(refusal)?;
        mcp.refuse_duplicates(native).map_err(refusal)?;
        let native = native.iter().map(native_tool);
        let catalog: Vec<_> = native.chain(mcp.tools().iter().cloned()).collect();
        let sources: Vec<_> = [native_source()]
            .into_iter()
            .chain(mcp.sources().iter().cloned())
            .collect();
        let participant = request.participant.id.as_str();
        let provided = provided::admit(&request.tools, participant, &catalog, &sources)?;
        Ok(Self {
            catalog: catalog.into_iter().chain(provided.clone()).collect(),
            provided: provided.into(),
            sources,
            mcp,
        })
    }

    pub(crate) fn provided(&self) -> impl Iterator<Item = &ToolDefinition> {
        self.provided.iter()
    }
}

pub(crate) fn attach_support() -> FeatureSupport {
    let transports = raw(&[TOOL_SOURCE_PROCESS, TOOL_SOURCE_REMOTE]);
    FeatureSupport {
        level: SupportLevel::NATIVE,
        modes: vec![MODE_SESSION_OPEN.into(), MODE_REMOTE.into()],
        limits: BTreeMap::from([(LIMIT_TRANSPORTS.into(), transports)]),
        ..FeatureSupport::default()
    }
}

pub(crate) fn native_source() -> ToolSourceDescriptor {
    ToolSourceDescriptor {
        id: NATIVE_SOURCE.into(),
        kind: "native".into(),
        display_name: NATIVE_SOURCE.into(),
        ..ToolSourceDescriptor::default()
    }
}

fn native_tool(tool: &Tool) -> ToolDefinition {
    ToolDefinition {
        name: tool.name.clone(),
        description: tool.description.clone(),
        input_schema: Some(raw(&tool.parameters)),
        execution_owner: ENDPOINT_ID.into(),
        source: NATIVE_SOURCE.into(),
        ..ToolDefinition::default()
    }
}

fn refusal(error: McpSessionError) -> Error {
    let (source, field, detail) = match error {
        McpSessionError::Attachment(refused) => (refused.source_id, refused.field, refused.detail),
        McpSessionError::DuplicateTool { tool_source, .. } => (
            tool_source,
            None,
            "an MCP tool name already resolves to a catalog entry",
        ),
        error => return Error::harness(error),
    };
    Error::UnsupportedControl(Box::new(UnsupportedControl {
        feature: FEATURE_TOOL_SOURCES_ATTACH.into(),
        reason: CONTROL_UNSATISFIABLE,
        source,
        field: field.unwrap_or_default(),
        detail: detail.into(),
        ..UnsupportedControl::default()
    }))
}
