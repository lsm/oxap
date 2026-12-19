use std::collections::{BTreeMap, HashSet};

use oxap_adapter::{Error, UnsupportedControl, CONTROL_UNSATISFIABLE};
use oxap_protocol::{
    FeatureSupport, ParticipantId, SessionId, SupportLevel, ToolDefinition, ToolSourceDescriptor,
    ToolsListResponse, FEATURE_TOOLS_PROVIDE, LIMIT_MAX_TOOLS, LIMIT_NAME_PATTERN,
    LIMIT_SCHEMA_DIALECT, TOOL_SOURCE_MCP, TOOL_SOURCE_NATIVE, TOOL_SOURCE_PROCESS,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::value::{to_raw_value, RawValue};

use crate::native::{source, InitFrame, Raw};

const NATIVE_SOURCE: &str = "claude-code-native";

pub(crate) fn native_source() -> ToolSourceDescriptor {
    ToolSourceDescriptor {
        id: NATIVE_SOURCE.into(),
        kind: TOOL_SOURCE_NATIVE.into(),
        display_name: "Claude Code built-in tools".into(),
        ..ToolSourceDescriptor::default()
    }
}

#[derive(Default)]
pub(crate) struct Catalog {
    observed: Option<ToolsListResponse>,
    pub(crate) provided: Vec<ToolDefinition>,
    attribution: BTreeMap<String, String>,
    served: bool,
}

impl Catalog {
    pub(crate) fn provided_tool(&self, native_name: &str) -> Option<&ToolDefinition> {
        let name = native_name.strip_prefix(SDK_PREFIX)?;
        self.provided.iter().find(|tool| tool.name == name)
    }

    pub(crate) fn policy_name<'a>(&'a self, native_name: &'a str) -> &'a str {
        self.provided_tool(native_name)
            .map_or(native_name, |tool| tool.name.as_str())
    }

    pub(crate) fn attribution_for(&self, name: &str) -> &str {
        if self.provided_tool(name).is_some() {
            return NATIVE_SOURCE;
        }
        self.attribution.get(name).map_or("", String::as_str)
    }

    pub(crate) fn observe(&mut self, init: &InitFrame) {
        let mut seen = HashSet::new();
        let servers: Vec<_> = init
            .mcp_servers
            .iter()
            .map(|server| server.name.as_str())
            .filter(|name| *name != SDK_SERVER || self.provided.is_empty())
            .filter(|name| !name.is_empty() && seen.insert(*name))
            .collect();
        let mut sources = vec![native_source()];
        sources.extend(servers.iter().map(|name| ToolSourceDescriptor {
            id: format!("mcp:{name}"),
            kind: TOOL_SOURCE_PROCESS.into(),
            protocol: TOOL_SOURCE_MCP.into(),
            display_name: (*name).into(),
            ..ToolSourceDescriptor::default()
        }));
        seen.clear();
        let mut tools: Vec<_> = init
            .tools
            .iter()
            .flatten()
            .filter(|name| !name.is_empty() && seen.insert(name.as_str()))
            .map(|name| ToolDefinition {
                name: name.clone(),
                input_schema: Some(
                    RawValue::from_string(r#"{"type":"object"}"#.into()).expect("literal JSON"),
                ),
                execution_owner: "claude-code".into(),
                source: source_for(name, &servers),
                features: BTreeMap::from([(
                    "action.tools.execute".into(),
                    FeatureSupport {
                        level: SupportLevel::UNAVAILABLE,
                        reason: "the CLI executes its own tools".into(),
                        ..FeatureSupport::default()
                    },
                )]),
                ..ToolDefinition::default()
            })
            .collect();
        for tool in &self.provided {
            let qualified = format!("{SDK_PREFIX}{}", tool.name);
            let named = |entry: &ToolDefinition| entry.name == qualified || entry.name == tool.name;
            let at = tools.iter().position(named).unwrap_or(tools.len());
            tools.retain(|entry| !named(entry));
            tools.insert(at, tool.clone());
        }
        if !self.served {
            let native_tools = tools.iter().filter(|tool| tool.source == NATIVE_SOURCE);
            self.attribution.clear();
            self.attribution
                .extend(native_tools.map(|tool| (tool.name.clone(), tool.source.clone())));
        }
        self.observed = Some(ToolsListResponse {
            sources,
            tools,
            ..ToolsListResponse::default()
        });
    }

    pub(crate) fn list(&mut self, session_id: Option<SessionId>) -> ToolsListResponse {
        if let (Some(_), Some(current)) = (&session_id, &self.observed) {
            self.attribution = current
                .tools
                .iter()
                .map(|tool| (tool.name.clone(), tool.source.clone()))
                .collect();
            self.served = true;
            return ToolsListResponse {
                session_id,
                ..current.clone()
            };
        }
        let tools = session_id.as_ref().map(|_| self.provided.clone());
        ToolsListResponse {
            session_id,
            sources: vec![native_source()],
            tools: tools.unwrap_or_default(),
        }
    }
}

fn source_for(name: &str, servers: &[&str]) -> String {
    name.strip_prefix("mcp__")
        .and_then(|rest| {
            servers
                .iter()
                .filter(|server| server_matches(rest, server))
                .max_by_key(|server| server.len())
        })
        .map_or_else(|| NATIVE_SOURCE.into(), |server| format!("mcp:{server}"))
}

fn server_matches(rest: &str, server: &str) -> bool {
    rest.strip_prefix(server)
        .is_some_and(|suffix| suffix.starts_with("__"))
}

pub(crate) const SDK_SERVER: &str = "oxap";
const SDK_SERVER_VERSION: &str = "0.1";
pub(crate) const SDK_PREFIX: &str = "mcp__oxap__";
const MAX_TOOLS: usize = 64;
const NAME_LIMIT: usize = 64 - SDK_PREFIX.len();
const DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";
const NAME_PATTERN: &str = concat!(
    "^(?:[a-ln-zA-Z0-9_-][a-zA-Z0-9_-]{0,52}|m(?:[abd-zA-Z0-9_-][a-zA-Z0-9_-]{0,51})?|",
    "mc(?:[a-oq-zA-Z0-9_-][a-zA-Z0-9_-]{0,50})?|mcp(?:[a-zA-Z0-9-][a-zA-Z0-9_-]{0,49})?|",
    "mcp_(?:[a-zA-Z0-9-][a-zA-Z0-9_-]{0,48})?)$",
);

pub(crate) fn limits() -> BTreeMap<String, Box<RawValue>> {
    [
        (LIMIT_MAX_TOOLS, json!(MAX_TOOLS)),
        (LIMIT_NAME_PATTERN, json!(NAME_PATTERN)),
        (LIMIT_SCHEMA_DIALECT, json!(DIALECT)),
    ]
    .into_iter()
    .map(|(key, limit)| (key.to_owned(), to_raw_value(&limit).expect("literal JSON")))
    .collect()
}

pub(crate) fn admit(tools: &mut [ToolDefinition], opener: &ParticipantId) -> Result<(), Error> {
    let refuse = |tool: &ToolDefinition, source: &str, detail: &str| {
        Error::UnsupportedControl(Box::new(UnsupportedControl {
            feature: FEATURE_TOOLS_PROVIDE.into(),
            reason: CONTROL_UNSATISFIABLE,
            tool: tool.name.clone(),
            source: source.into(),
            detail: detail.into(),
            ..UnsupportedControl::default()
        }))
    };
    if let Some(extra) = tools.get(MAX_TOOLS) {
        return Err(refuse(extra, "", "at most 64 tools may be provided"));
    }
    let owner = match opener.as_str() {
        "" => "user",
        id => id,
    };
    let mut seen = HashSet::new();
    for tool in tools {
        let name = tool.name.as_str();
        let allowed_chars = |byte: u8| byte.is_ascii_alphanumeric() || b"_-".contains(&byte);
        if name.is_empty()
            || name.len() > NAME_LIMIT
            || !name.bytes().all(allowed_chars)
            || name.starts_with("mcp__")
            || !seen.insert(name)
        {
            return Err(refuse(tool, "", "tool name is duplicate or outside limits"));
        }
        if tool.execution_owner.as_str() != owner {
            return Err(refuse(tool, "", "execution_owner must be the opener"));
        }
        if tool.source != NATIVE_SOURCE {
            return Err(refuse(tool, &tool.source, "undeclared tool source"));
        }
        let schema = tool.input_schema.as_deref().map_or("null", RawValue::get);
        let fields: Option<BTreeMap<String, Box<RawValue>>> = source::decode(schema)
            .map_err(|_| refuse(tool, "", "input_schema must be an object"))?;
        if let Some(dialect) = fields.as_ref().and_then(|fields| fields.get("$schema")) {
            let allowed = source::decode::<Option<String>>(dialect.get())
                .is_ok_and(|name| name.is_none_or(|name| name.is_empty() || name == DIALECT));
            if !allowed {
                return Err(refuse(tool, "", "input_schema needs the 2020-12 dialect"));
            }
        }
        if fields.is_none() {
            tool.input_schema =
                Some(to_raw_value(&json!({"type":"object"})).expect("literal JSON"));
        }
    }
    Ok(())
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Message {
    #[serde(deserialize_with = "source::raw")]
    pub(crate) id: Raw,
    pub(crate) method: String,
    pub(crate) params: serde_json::Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ListedTool<'a> {
    name: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    description: &'a str,
    input_schema: &'a Raw,
}

pub(crate) fn discover(tools: &[ToolDefinition], message: Message) -> Result<Raw, Error> {
    let Some(id) = message.id else {
        return Ok(None);
    };
    let result = match message.method.as_str() {
        "initialize" => to_raw_value(&json!({
            "protocolVersion": message.params["protocolVersion"].as_str()
                .filter(|version| !version.is_empty()).unwrap_or("2025-11-25"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": SDK_SERVER, "version": SDK_SERVER_VERSION}
        })),
        "ping" => to_raw_value(&json!({})),
        "tools/list" => {
            let listed: Vec<_> = tools
                .iter()
                .map(|tool| ListedTool {
                    name: &tool.name,
                    description: &tool.description,
                    input_schema: &tool.input_schema,
                })
                .collect();
            to_raw_value(&BTreeMap::from([("tools", listed)]))
        }
        _ => return reply(&id, "error", METHOD_NOT_FOUND),
    }
    .map_err(Error::harness)?;
    reply(&id, "result", result.get())
}

const METHOD_NOT_FOUND: &str = r#"{"code":-32601,"message":"method not found"}"#;

pub(crate) fn reply(id: &RawValue, key: &str, payload: &str) -> Result<Raw, Error> {
    let body = format!(r#"{{"mcp_response":{{"jsonrpc":"2.0","id":{id},"{key}":{payload}}}}}"#);
    RawValue::from_string(body)
        .map(Some)
        .map_err(Error::harness)
}

#[cfg(test)]
#[path = "../tests/support/catalog_attribution.rs"]
mod attribution_tests;
