use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use oxap_adapter::{Error, ToolCatalog};
use oxap_protocol::{
    ToolDefinition, ToolSourceDescriptor, ToolsListRequest, ToolsListResponse, FEATURE_TOOLS_LIST,
};
use serde::Deserialize;
use serde_json::{json, value::RawValue};

use crate::adapter::{decode_reply, ENDPOINT_ID};
use crate::session::{hold, Inner, Shared};

const MAX_MCP_STATUS_PAGES: usize = 4;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    data: Vec<Server>,
    next_cursor: Option<String>,
}

impl oxap_adapter::gojson::Decode for Page {}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Server {
    pub(crate) name: String,
    http_origin: Option<String>,
    pub(crate) tools: BTreeMap<String, Tool>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Tool {
    pub(crate) name: String,
    description: Option<String>,
    input_schema: Box<RawValue>,
}

impl Shared {
    pub(crate) fn tools(&self, request: ToolsListRequest) -> Result<ToolCatalog, Error> {
        let _listing = hold(&self.listing);
        let state = self.state()?;
        let allows_degraded = request.allows_degraded(FEATURE_TOOLS_LIST);
        let id = request.session_id.filter(|id| !id.as_str().is_empty());
        if id.as_ref().is_some_and(|id| *id != state.session_id) {
            return Err(Error::RunNotFound);
        }
        if !allows_degraded {
            return Err(Error::DegradedControl(FEATURE_TOOLS_LIST.into()));
        }
        let mut catalog = ToolCatalog {
            revision: self.route.revision.clone(),
            tools: ToolsListResponse {
                session_id: id,
                ..ToolsListResponse::default()
            },
        };
        if catalog.tools.session_id.is_none() {
            return Ok(catalog);
        }
        catalog.tools.sources = state.sources;
        let mut sources: HashSet<_> = catalog
            .tools
            .sources
            .iter()
            .map(|source| source.id.clone())
            .collect();
        let mut attribution = HashMap::new();
        let cached = hold(&self.route.selection).catalog_for_listing();
        let servers = match cached {
            Some(servers) => servers,
            None => list_mcp(&*self.client, &self.thread_id)?,
        };
        for server in servers {
            if server.name.is_empty() {
                return Err(Error::Harness("Codex listed an unnamed MCP server".into()));
            }
            if sources.insert(server.name.clone()) {
                catalog.tools.sources.push(ToolSourceDescriptor {
                    id: server.name.clone(),
                    kind: if server.http_origin.is_some_and(|origin| !origin.is_empty()) {
                        "remote"
                    } else {
                        "process"
                    }
                    .into(),
                    protocol: "mcp".into(),
                    ..ToolSourceDescriptor::default()
                });
            }
            for tool in server.tools.into_values() {
                let name = mcp_tool_name(&server.name, &tool.name);
                if tool.name.is_empty()
                    || !tool.input_schema.get().starts_with('{')
                    || attribution
                        .insert(name.clone(), server.name.clone())
                        .is_some()
                {
                    return Err(Error::Harness(
                        "Codex listed an invalid or duplicate MCP tool".into(),
                    ));
                }
                catalog.tools.tools.push(ToolDefinition {
                    name,
                    description: tool.description.unwrap_or_default(),
                    input_schema: Some(tool.input_schema),
                    execution_owner: ENDPOINT_ID.into(),
                    source: server.name.clone(),
                    ..ToolDefinition::default()
                });
            }
        }
        catalog
            .tools
            .tools
            .sort_unstable_by(|a, b| a.name.cmp(&b.name));
        let mut inner = self.lock();
        if inner.closed {
            return Err(Error::SessionClosed);
        }
        inner.served_tools = Some(attribution);
        Ok(catalog)
    }
}

pub(crate) fn mcp_tool_name(server: &str, tool: &str) -> String {
    format!("mcp.{server}.{tool}")
}

impl Inner {
    pub(crate) fn mcp_source(&self, server: &str, name: &str) -> String {
        if let Some(tools) = &self.served_tools {
            return tools.get(name).cloned().unwrap_or_default();
        }
        self.state
            .sources
            .iter()
            .find(|source| source.id == server)
            .map(|source| source.id.clone())
            .unwrap_or_default()
    }
}

pub(crate) fn list_mcp(
    client: &dyn crate::client::Client,
    thread_id: &str,
) -> Result<Vec<Server>, Error> {
    let mut cursor = None;
    let mut servers = Vec::new();
    let mut cursors = HashSet::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    for page_index in 0..MAX_MCP_STATUS_PAGES {
        if Instant::now() >= deadline {
            return Err(Error::Harness("Codex MCP tool catalog timed out".into()));
        }
        let method = "mcpServerStatus/list";
        let unavailable = |_| Error::Harness("Codex could not list the thread's MCP tools".into());
        let params =
            serde_json::value::to_raw_value(&json!({"threadId": thread_id, "cursor": cursor}))
                .map_err(|_| {
                    Error::Harness("Codex could not encode the MCP catalog query".into())
                })?;
        let reply = client
            .call_query(method, params, deadline)
            .map_err(unavailable)?;
        let page: Page = decode_reply(method, &reply).map_err(unavailable)?;
        servers.extend(page.data);
        let Some(next) = page.next_cursor.filter(|next| !next.is_empty()) else {
            return Ok(servers);
        };
        if page_index == MAX_MCP_STATUS_PAGES - 1 {
            return Err(Error::Harness(
                "Codex MCP tool catalog exceeded the page limit".into(),
            ));
        }
        if !cursors.insert(next.clone()) {
            return Err(Error::Harness(
                "Codex repeated an MCP catalog cursor".into(),
            ));
        }
        cursor = Some(next);
    }
    Err(Error::Harness(
        "Codex MCP tool catalog exceeded the page limit".into(),
    ))
}
