use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use serde_json::Value;

use crate::config::{document, parse_error};
use crate::provider::Served;
use crate::service_yaml;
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
    pub save_sessions: Option<bool>,
    path: String,
    members: BTreeMap<String, Value>,
}

impl AgentService {
    pub fn load(path: &Path) -> Result<Option<Self>, ConfigError> {
        let yaml = path
            .extension()
            .is_some_and(|kind| kind == "yaml" || kind == "yml");
        let refuse = |reason: String| parse_error(path, format!("service document: {reason}"));
        let service = if yaml {
            service_yaml::parse(&std::fs::read(path)?).map_err(refuse)?
        } else {
            Value::Object(document(path)?.into_iter().collect())
        };
        if !service.is_object() {
            return Err(refuse("the file: must be an object".into()));
        }
        if !yaml && !SERVICES.iter().any(|name| service.get(name).is_some()) {
            return Ok(None);
        }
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
            save_sessions: members.get("save_sessions").and_then(Value::as_bool),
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

#[cfg(test)]
mod tests {
    use serde_json::Value;

    fn block(value: &Value, indent: usize, out: &mut String) {
        for (name, child) in value.as_object().unwrap() {
            out.push_str(&format!("{:indent$}{name}:", ""));
            match child {
                Value::Object(members) if !members.is_empty() => {
                    out.push('\n');
                    block(child, indent + 2, out);
                }
                _ => out.push_str(&format!(" {child} # {name}\n")),
            }
        }
    }

    #[test]
    fn a_shared_document_reads_the_same_as_yaml_and_the_schema_still_checks_it() {
        for (cases, valid) in [
            (
                include_str!("../../../go/validation/testdata/service-valid.json"),
                true,
            ),
            (
                include_str!("../../../go/validation/testdata/service-invalid.json"),
                false,
            ),
        ] {
            let cases: Vec<Value> = serde_json::from_str(cases).unwrap();
            assert!(!cases.is_empty());
            for case in cases {
                let document = if valid { case } else { case["config"].clone() };
                let mut text = String::new();
                block(&document, 0, &mut text);
                let read = crate::service_yaml::parse(text.as_bytes()).unwrap();
                assert!(!valid || read == document, "{text}");
                assert_eq!(super::check(&read).is_ok(), valid, "{text}");
            }
        }
    }
}
