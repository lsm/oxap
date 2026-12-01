use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use oxap_protocol::Envelope;
use serde_json::Value;

use crate::diagnostic::sort_diagnostics;
use crate::pack::{CompiledPacks, PackLoadError, PackLoader};
use crate::schema::{compile, compile_mode, SchemaError, SCHEMAS};
use crate::state::State;
use crate::trace::{duplicate_key, parse_trace};
use crate::{codes, Diagnostic, Phase, ValidationResult};

const AUTH_REPLY: &str = "auth.login.reply.request";
const COMBINATORS: [&str; 3] = ["oneOf", "anyOf", "allOf"];

enum Schemas {
    Core(jsonschema::Validator),
    Packed(Arc<CompiledPacks>),
}

#[doc = include_str!("../PACKS.md")]
pub struct Validator {
    core: Schemas,
    tolerant: bool,
}

impl Validator {
    pub fn new() -> Result<Self, SchemaError> {
        Ok(Self {
            core: Schemas::Core(compile("envelope.schema.json")?),
            tolerant: false,
        })
    }

    pub fn with_packs(directories: &[PathBuf]) -> Result<Self, PackLoadError> {
        Ok(Self {
            core: Schemas::Packed(Arc::new(PackLoader::load(directories)?)),
            tolerant: false,
        })
    }

    pub fn tolerant() -> Result<Self, SchemaError> {
        Ok(Self {
            core: Schemas::Core(compile_mode("envelope.schema.json", true)?),
            tolerant: true,
        })
    }

    pub fn tolerant_with_packs(directories: &[PathBuf]) -> Result<Self, PackLoadError> {
        Ok(Self {
            core: Schemas::Packed(Arc::new(PackLoader::load(directories)?.into_tolerant()?)),
            tolerant: true,
        })
    }

    pub fn validate(&self, data: &[u8], fixture: &str) -> ValidationResult {
        let items = match parse_trace(data, fixture) {
            Ok(items) => items,
            Err(mut diagnostic) => {
                if contains_auth_reply(&String::from_utf8_lossy(data)) {
                    diagnostic.message =
                        "malformed auth reply trace (sensitive answer redacted)".to_owned();
                }
                return ValidationResult {
                    diagnostics: vec![*diagnostic],
                };
            }
        };
        let mut diagnostics = Vec::new();
        let mut envelopes = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let raw = item.raw.get();
            let sensitive = contains_auth_reply(raw);
            let redacted = |plain: String, redaction: &str| {
                if sensitive {
                    redaction.to_owned()
                } else {
                    plain
                }
            };
            let value: Value = match serde_json::from_str(raw) {
                Ok(value) => value,
                Err(err) => {
                    let message = redacted(
                        err.to_string(),
                        "malformed auth reply (sensitive answer redacted)",
                    );
                    diagnostics.push(
                        Diagnostic::new(fixture, Phase::Decode, codes::MALFORMED_JSON, message)
                            .at(index, item.line),
                    );
                    continue;
                }
            };
            if let Some(key) = duplicate_key(raw) {
                let message = redacted(
                    format!("duplicate object key {key:?}"),
                    "duplicate key in auth reply (sensitive answer redacted)",
                );
                diagnostics.push(
                    Diagnostic::new(fixture, Phase::Decode, codes::DUPLICATE_KEY, message)
                        .at(index, item.line),
                );
                continue;
            }
            if let Some(mut diagnostic) = self.schema_diagnostic(&value, fixture) {
                diagnostic = diagnostic.at(index, item.line);
                if sensitive {
                    diagnostic.message =
                        "invalid auth reply (sensitive answer redacted)".to_owned();
                    diagnostic.expected.clear();
                    diagnostic.actual.clear();
                }
                diagnostics.push(diagnostic);
                continue;
            }
            if let Some(diagnostic) = crate::usage::diagnostic(raw, &value, fixture) {
                diagnostics.push(diagnostic.at(index, item.line));
                continue;
            }
            match Envelope::parse(raw.as_bytes()) {
                Ok(envelope) => envelopes.push(envelope),
                Err(err) => {
                    let message = redacted(
                        err.to_string(),
                        "malformed auth reply envelope (sensitive answer redacted)",
                    );
                    diagnostics.push(
                        Diagnostic::new(fixture, Phase::Decode, codes::MALFORMED_JSON, message)
                            .at(index, item.line),
                    );
                }
            }
        }
        if diagnostics.is_empty() {
            let mut state = State::new(fixture);
            state.tolerant = self.tolerant;
            if let Schemas::Packed(packs) = &self.core {
                state.packs = Some(Arc::clone(packs));
            }
            for (index, envelope) in envelopes.iter().enumerate() {
                state.apply(index, items[index].line, envelope);
            }
            state.close();
            diagnostics = state.diagnostics;
        }
        sort_diagnostics(&mut diagnostics);
        ValidationResult { diagnostics }
    }

    pub fn schema_diagnostic(&self, value: &Value, fixture: &str) -> Option<Diagnostic> {
        match &self.core {
            Schemas::Packed(packs) => packs.validate_schema(value, fixture).err().map(|d| *d),
            Schemas::Core(schema) => Self::diagnose_schema(
                schema,
                value,
                fixture,
                value.get("type").and_then(Value::as_str),
                None,
            ),
        }
    }

    pub(crate) fn diagnose_schema(
        schema: &jsonschema::Validator,
        value: &Value,
        fixture: &str,
        preferred_type: Option<&str>,
        branch_index: Option<usize>,
    ) -> Option<Diagnostic> {
        if schema.is_valid(value) {
            return None;
        }
        let list = serde_json::to_value(schema.evaluate(value).list()).unwrap_or_default();
        let selected = branch_index.map(|index| index.to_string());
        let details: Vec<&Value> = list
            .get("details")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|detail| detail.get("errors").is_some())
            .filter(|detail| {
                selected.as_ref().is_none_or(|selected| {
                    let path = detail["evaluationPath"].as_str().unwrap_or_default();
                    path.strip_prefix("/oneOf/")
                        .or_else(|| path.strip_prefix("/anyOf/"))
                        .is_none_or(|path| path.split('/').next() == Some(selected.as_str()))
                })
            })
            .collect();
        let paths: Vec<&str> = details
            .iter()
            .map(|detail| {
                detail
                    .get("evaluationPath")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            })
            .collect();
        let mut leaves: Vec<(Option<&'static str>, String, String)> = Vec::new();
        for (detail, path) in details.iter().zip(&paths) {
            let Some(errors) = detail.get("errors").and_then(Value::as_object) else {
                continue;
            };
            let pointer = detail
                .get("instanceLocation")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let explained = paths
                .iter()
                .any(|other| other.len() > path.len() && other.starts_with(&format!("{path}/")));
            for (keyword, messages) in errors {
                if explained && COMBINATORS.contains(&keyword.as_str()) {
                    continue;
                }
                let messages = match messages {
                    Value::Array(items) => items
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect(),
                    Value::String(message) => vec![message.clone()],
                    other => vec![other.to_string()],
                };
                for message in messages {
                    leaves.push((branch_of(path), pointer.to_owned(), message));
                }
            }
        }
        if let Some(want) = preferred_type.and_then(|kind| envelope_branches().get(kind)) {
            let preferred: Vec<_> = leaves
                .iter()
                .filter(|(branch, _, _)| branch.is_none_or(|b| b == want.as_str()))
                .cloned()
                .collect();
            if !preferred.is_empty() {
                leaves = preferred;
            }
        }
        let (pointer, message) = leaves
            .into_iter()
            .map(|(_, pointer, message)| (pointer, message))
            .min()
            .unwrap_or_else(|| {
                (
                    String::new(),
                    "the envelope does not match its schema".to_owned(),
                )
            });
        let mut diagnostic =
            Diagnostic::new(fixture, Phase::Schema, codes::SCHEMA_INVALID, message);
        diagnostic.pointer = pointer;
        Some(diagnostic)
    }
}

pub(crate) fn contains_auth_reply(raw: &str) -> bool {
    raw.contains(AUTH_REPLY)
        || serde_json::from_str::<Value>(raw)
            .is_ok_and(|value| value.get("type").and_then(Value::as_str) == Some(AUTH_REPLY))
}

struct Branches {
    by_type: BTreeMap<String, String>,
    by_index: Vec<Option<String>>,
}

fn branches() -> &'static Branches {
    static BRANCHES: OnceLock<Branches> = OnceLock::new();
    BRANCHES.get_or_init(|| {
        let text = SCHEMAS
            .iter()
            .find(|(name, _)| *name == "envelope.schema.json")
            .map(|(_, text)| *text);
        let root: Value = text
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default();
        let mut by_type = BTreeMap::new();
        if let Some(defs) = root.get("$defs").and_then(Value::as_object) {
            for (name, def) in defs {
                if let Some(constant) = def
                    .pointer("/properties/type/const")
                    .and_then(Value::as_str)
                {
                    by_type.insert(constant.to_owned(), name.clone());
                }
            }
        }
        let by_index = root
            .get("oneOf")
            .and_then(Value::as_array)
            .map(|members| {
                members
                    .iter()
                    .map(|member| {
                        let name = member.get("$ref")?.as_str()?.strip_prefix("#/$defs/")?;
                        by_type
                            .values()
                            .find(|known| known.as_str() == name)
                            .cloned()
                    })
                    .collect()
            })
            .unwrap_or_default();
        Branches { by_type, by_index }
    })
}

pub(crate) fn envelope_branches() -> &'static BTreeMap<String, String> {
    &branches().by_type
}

fn branch_of(schema_location: &str) -> Option<&'static str> {
    let rest = schema_location
        .strip_prefix("/oneOf/")
        .or_else(|| schema_location.strip_prefix("/anyOf/"))?;
    let index: usize = rest.split('/').next()?.parse().ok()?;
    branches().by_index.get(index)?.as_deref()
}

#[cfg(test)]
mod tests {
    use super::Validator;
    use serde_json::json;

    #[test]
    fn diagnostics_select_the_declared_root_alternative_for_either_union() {
        for union in ["oneOf", "anyOf"] {
            let mut schema = json!({"type":"object"});
            schema[union] = json!([
                {"required":["unrelated"]},
                {"properties":{"payload":{"const":true}}}
            ]);
            let compiled = jsonschema::validator_for(&schema).unwrap();
            let diagnostic = Validator::diagnose_schema(
                &compiled,
                &json!({"payload":false}),
                "synthetic",
                None,
                Some(1),
            )
            .unwrap();
            assert_eq!(diagnostic.code, "schema_invalid");
            assert_eq!(diagnostic.pointer, "/payload", "{union}");
        }
    }
}
