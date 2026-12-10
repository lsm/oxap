use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use serde_json::Value;

use crate::config::{document, parse_error};
use crate::provider::Served;
use crate::{ConfigError, Registry, RegistryOptions};

const SERVICES: [&str; 3] = ["agent", "provider", "hub"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Binding {
    Raw { adapter: String },
    MultiSession,
    Http { address: String },
}

pub struct AgentService {
    pub binding: Binding,
    pub session_history: Option<String>,
    path: String,
    members: BTreeMap<String, Value>,
}

impl AgentService {
    pub fn load(path: &Path) -> Result<Option<Self>, ConfigError> {
        let yaml = path
            .extension()
            .is_some_and(|kind| kind == "yaml" || kind == "yml");
        let top = document(path).map_err(|err| match err {
            ConfigError::Parse { .. } if yaml => parse_error(
                path,
                "service document: unavailable: the Rust server reads JSON only".into(),
            ),
            err => err,
        })?;
        if !SERVICES.iter().any(|service| top.contains_key(*service)) {
            return Ok(None);
        }
        let refuse = |reason: String| parse_error(path, format!("service document: {reason}"));
        let service = Value::Object(top.into_iter().collect());
        check(&service).map_err(refuse)?;
        if service.get("provider").is_some() {
            return Err(refuse(
                "unavailable: provider is not served by the Rust server".into(),
            ));
        }
        let members: BTreeMap<String, Value> =
            serde_json::from_value(service["agent"].clone()).map_err(|_| refuse("agent".into()))?;
        let unserved = |place: String| {
            refuse(format!(
                "unavailable: {place} is not served by the Rust server"
            ))
        };
        for (member, unused) in [
            ("park_after", Value::from(0)),
            ("save_sessions", Value::from(false)),
            ("session_tool_sources", Value::Null),
        ] {
            if members.get(member).is_some_and(|value| *value != unused) {
                return Err(unserved(format!("agent.{member}")));
            }
        }
        for (section, fields) in [
            ("adapters", ["model_provider", "model_endpoint"]),
            ("tool_sources", ["auth", "headers"]),
        ] {
            let entries = members.get(section).and_then(Value::as_object);
            for (name, entry) in entries.into_iter().flatten() {
                if let Some(field) = fields.iter().find(|field| !entry[**field].is_null()) {
                    return Err(unserved(format!("agent.{section}.{name}.{field}")));
                }
            }
        }
        let text = |member: &str| members.get(member).and_then(Value::as_str);
        let binding = match (text("http"), text("adapter")) {
            (Some(address), _) => Binding::Http {
                address: address.replace("localhost", "127.0.0.1"),
            },
            (None, Some(adapter)) if members["adapters"].get(adapter).is_none() => {
                return Err(refuse(format!(
                    "agent.adapter names {adapter:?}, which agent.adapters does not hold"
                )));
            }
            (None, Some(adapter)) => Binding::Raw {
                adapter: adapter.to_owned(),
            },
            (None, None) => Binding::MultiSession,
        };
        Ok(Some(Self {
            binding,
            session_history: text("session_history").map(str::to_owned),
            path: path.display().to_string(),
            members,
        }))
    }

    pub fn registry(
        &self,
        environ: impl Fn(&str) -> Option<String>,
        options: RegistryOptions,
        models: impl Fn() -> Arc<Served>,
    ) -> Result<Registry, ConfigError> {
        let raw = matches!(self.binding, Binding::Raw { .. });
        let path = Path::new(&self.path);
        Registry::build(path, &self.members, environ, options, raw, Some(&models))
    }
}

fn check(service: &Value) -> Result<(), String> {
    let schema = include_str!("../../../schema/server.schema.json");
    let schema: Value = serde_json::from_str(schema).map_err(|err| err.to_string())?;
    let rules = jsonschema::draft202012::new(&schema).map_err(|err| err.to_string())?;
    rules.validate(service).map_err(|err| {
        let place = err.instance_path().to_string();
        format!("{place:?}: {}", err.masked())
    })
}
