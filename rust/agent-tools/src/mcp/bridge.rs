use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use oxap_provider::{ContentPart, TextPart, Tool, ToolCall, ToolResult};
use serde_json::value::RawValue;
use serde_json::{json, Map, Value};

use super::{Error, ServerConfig, Session};
use crate::permission::Operation;

mod attachments;

pub use attachments::AttachmentRefusal;

pub const TOOL_PREFIX: &str = "mcp_";
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_TOOL_PAGES: usize = 100;

#[derive(Debug, Clone, PartialEq)]
pub struct McpTool {
    pub server: usize,
    pub mcp_name: String,
    pub label: String,
    pub definition: Tool,
    pub short_description: String,
    pub operation: Operation,
}

#[derive(Default)]
pub struct Bridge {
    sessions: Vec<Session>,
    tools: Vec<McpTool>,
    oauth_store: Option<(PathBuf, String)>,
}

impl Bridge {
    pub fn with_oauth_store(home: PathBuf, service: String) -> Self {
        Self {
            oauth_store: Some((home, service)),
            ..Self::default()
        }
    }

    pub fn load_config_json(&mut self, config: &str) -> Result<(), Error> {
        let parsed: Value = serde_json::from_str(config).map_err(|_| Error::InvalidConfig)?;
        let servers = match &parsed {
            Value::Object(object) => match object.get("mcp_servers") {
                Some(servers) => servers,
                None => return Ok(()),
            },
            other => other,
        };
        let configs = servers
            .as_array()
            .ok_or(Error::InvalidConfig)?
            .iter()
            .map(server_config)
            .collect::<Option<Vec<_>>>()
            .ok_or(Error::InvalidConfig)?;
        self.sessions.extend(configs.into_iter().map(|config| {
            let mut session = Session::new(config);
            session.oauth_store.clone_from(&self.oauth_store);
            session
        }));
        Ok(())
    }

    pub fn servers(&self) -> impl Iterator<Item = &ServerConfig> {
        self.sessions.iter().map(Session::config)
    }

    pub fn tools(&self) -> &[McpTool] {
        &self.tools
    }

    pub fn set_headers(&mut self, name: &str, headers: Vec<(String, String)>) {
        if let Some(session) = self
            .sessions
            .iter_mut()
            .find(|session| session.config().name == name)
        {
            session.set_headers(headers);
        }
    }

    pub fn source_for_tool(&self, name: &str) -> Option<&str> {
        let tool = self
            .tools
            .iter()
            .find(|tool| tool.definition.name == name)?;
        Some(&self.sessions[tool.server].config().name)
    }

    pub fn discover(&mut self) -> Result<(), Error> {
        for server in 0..self.sessions.len() {
            let session = &mut self.sessions[server];
            let remote = session.config().endpoint.is_some();
            let client_info = json!({
                "protocolVersion": if remote { "2025-03-26" } else { "2024-11-05" },
                "capabilities": {},
                "clientInfo": {"name": "oxap", "version": env!("CARGO_PKG_VERSION")},
            });
            let initialized =
                session.request("initialize", &client_info, Some(DISCOVERY_TIMEOUT), &|| {
                    false
                })?;
            let outcome = result(&initialized)?;
            if remote {
                let version = outcome["protocolVersion"]
                    .as_str()
                    .ok_or(Error::InvalidResponse)?;
                if version != "2025-03-26" {
                    return Err(Error::UnsupportedVersion(version.to_owned()));
                }
                session.set_initialized();
            }
            session.notify("notifications/initialized", &json!({}))?;
            let mut params = json!({});
            for page in 1.. {
                if page > MAX_TOOL_PAGES {
                    return Err(Error::InvalidResponse);
                }
                let listed = self.sessions[server].request(
                    "tools/list",
                    &params,
                    Some(DISCOVERY_TIMEOUT),
                    &|| false,
                )?;
                match self.add_tools(server, &listed)? {
                    Some(cursor) => params = json!({"cursor": cursor}),
                    None => break,
                }
            }
        }
        Ok(())
    }

    pub fn call(
        &mut self,
        call: &ToolCall,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<ToolResult, Error> {
        let tool = self
            .tools
            .iter()
            .find(|tool| tool.definition.name == call.name)
            .ok_or(Error::UnknownTool)?;
        let arguments: Value =
            serde_json::from_str(&call.arguments).map_err(|_| Error::InvalidArguments)?;
        let params = json!({"name": tool.mcp_name, "arguments": arguments});
        let bytes =
            self.sessions[tool.server].request_bytes("tools/call", &params, None, cancelled)?;
        let response: Value = serde_json::from_slice(&bytes).map_err(|_| Error::InvalidResponse)?;
        let answer = |text: String, is_error: bool| ToolResult {
            tool_call_id: call.id.clone(),
            tool_name: call.name.clone(),
            parts: vec![ContentPart::Text(TextPart { text })],
            is_error,
            ..ToolResult::default()
        };
        if let Some(message) = response["error"]["message"]
            .as_str()
            .filter(|m| !m.is_empty())
        {
            return Ok(answer(message.to_string(), true));
        }
        let outcome = result(&response)?
            .as_object()
            .ok_or(Error::InvalidResponse)?;
        Ok(answer(
            outcome_text(outcome, &bytes)?,
            outcome.get("isError") == Some(&Value::Bool(true)),
        ))
    }

    fn add_tools(&mut self, server: usize, response: &Value) -> Result<Option<String>, Error> {
        let listed = result(response)?
            .as_object()
            .ok_or(Error::InvalidResponse)?;
        let tools = listed
            .get("tools")
            .and_then(Value::as_array)
            .ok_or(Error::InvalidResponse)?;
        let cursor = match listed.get("nextCursor") {
            None => None,
            Some(cursor) => Some(cursor.as_str().ok_or(Error::InvalidResponse)?.to_string()),
        };
        let server_name = self.sessions[server].config().name.clone();
        for tool in tools {
            let tool = tool.as_object().ok_or(Error::InvalidResponse)?;
            let mcp_name = tool
                .get("name")
                .and_then(Value::as_str)
                .ok_or(Error::InvalidResponse)?;
            let description = tool
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("MCP tool");
            let base = format!(
                "{TOOL_PREFIX}{}_{}",
                sanitized(&server_name),
                sanitized(mcp_name)
            );
            let mut name = base.clone();
            let mut suffix = 2;
            while self.tools.iter().any(|tool| tool.definition.name == name) {
                name = format!("{base}_{suffix}");
                suffix += 1;
            }
            self.tools.push(McpTool {
                server,
                mcp_name: mcp_name.to_string(),
                label: format!("{server_name}: {mcp_name} (mcp)"),
                definition: Tool {
                    name,
                    description: format!("MCP tool from {server_name}: {description}"),
                    parameters: tool
                        .get("inputSchema")
                        .cloned()
                        .unwrap_or_else(|| json!({"type": "object"})),
                },
                short_description: format!("{description} (mcp)"),
                operation: if declared_destructive(tool) {
                    Operation::Destructive
                } else {
                    Operation::External
                },
            });
        }
        Ok(cursor)
    }
}

fn server_config(value: &Value) -> Option<ServerConfig> {
    let object = value.as_object()?;
    let text = |value: &Value| value.as_str().map(str::to_string);
    let endpoint = match object.get("endpoint") {
        Some(endpoint) => Some(text(endpoint)?),
        None => None,
    };
    let args = match object.get("args") {
        None => Vec::new(),
        Some(args) => args.as_array()?.iter().map(text).collect::<Option<_>>()?,
    };
    let env = match object.get("env") {
        None => Vec::new(),
        Some(env) => env
            .as_object()?
            .iter()
            .map(|(key, value)| Some((key.clone(), text(value)?)))
            .collect::<Option<_>>()?,
    };
    Some(ServerConfig {
        name: text(object.get("name")?)?,
        command: match object.get("command") {
            Some(command) => text(command)?,
            None if endpoint.is_some() => String::new(),
            None => return None,
        },
        args,
        env,
        endpoint,
        headers: Vec::new(),
    })
}

fn outcome_text(outcome: &Map<String, Value>, response: &[u8]) -> Result<String, Error> {
    let text = match outcome.get("content").and_then(Value::as_array) {
        Some(items) => items
            .iter()
            .map(|item| match item.get("type").and_then(Value::as_str) {
                Some("text") => item.get("text").and_then(Value::as_str).unwrap_or(""),
                _ => "[non-text MCP content]",
            })
            .collect::<Vec<_>>()
            .join("\n"),
        None => String::new(),
    };
    if !text.is_empty() {
        return Ok(text);
    }
    let envelope: BTreeMap<String, &RawValue> =
        serde_json::from_slice(response).map_err(|_| Error::InvalidResponse)?;
    let raw = envelope.get("result").ok_or(Error::InvalidResponse)?;
    let fields: BTreeMap<String, &RawValue> =
        serde_json::from_str(raw.get()).map_err(|_| Error::InvalidResponse)?;
    Ok(compact_json(
        fields.get("structuredContent").copied().unwrap_or(raw),
    ))
}

fn compact_json(raw: &RawValue) -> String {
    let mut quoted = false;
    let mut escaped = false;
    raw.get()
        .chars()
        .filter(|&character| {
            if quoted {
                if escaped {
                    escaped = false;
                } else if character == '\\' {
                    escaped = true;
                } else if character == '"' {
                    quoted = false;
                }
                true
            } else {
                quoted = character == '"';
                !character.is_ascii_whitespace()
            }
        })
        .collect()
}

fn result(response: &Value) -> Result<&Value, Error> {
    if response.get("error").is_some() {
        return Err(Error::ServerError);
    }
    response.get("result").ok_or(Error::InvalidResponse)
}

fn declared_destructive(tool: &Map<String, Value>) -> bool {
    let hint = |holder: Option<&Value>| {
        holder.and_then(|holder| holder.get("destructiveHint")) == Some(&Value::Bool(true))
    };
    hint(tool.get("annotations")) || tool.get("destructiveHint") == Some(&Value::Bool(true))
}

fn sanitized(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() {
                byte as char
            } else {
                '_'
            }
        })
        .collect()
}
