use std::collections::HashMap;

use oxap_provider_catalog::{request_url_for_base, Catalog, EnvironmentValue};
use serde_json::value::RawValue;

use crate::{Model, StopReason};

pub const OLLAMA_LOCAL_BASE_URL: &str = "http://127.0.0.1:11434";
pub const OLLAMA_CLOUD_BASE_URL: &str = "https://ollama.com";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OllamaToolCall {
    pub name: String,
    pub arguments: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OllamaLine {
    pub text: Option<String>,
    pub tool_calls: Vec<OllamaToolCall>,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub done_reason: Option<String>,
}

impl OllamaLine {
    pub fn stop_reason(&self) -> Option<StopReason> {
        match self.done_reason.as_deref() {
            Some("length") => Some(StopReason::Length),
            Some("stop") => Some(StopReason::Stop),
            _ => None,
        }
    }
}

pub fn ollama_request_url(model: &Model, env: &[EnvironmentValue], api_key: &str) -> String {
    let names = Catalog::embedded().base_url_env("ollama");
    let from_env = env
        .iter()
        .find(|held| names.contains(&held.name) && !held.value.is_empty())
        .map(|held| held.value.as_str());
    let base = model
        .base_url
        .as_deref()
        .filter(|base| !base.is_empty())
        .or(from_env)
        .unwrap_or(if api_key.is_empty() {
            OLLAMA_LOCAL_BASE_URL
        } else {
            OLLAMA_CLOUD_BASE_URL
        });
    request_url_for_base(base, "ollama").unwrap_or_default()
}

type Object = HashMap<String, Box<RawValue>>;

fn member<T: serde::de::DeserializeOwned>(object: &Object, key: &str) -> Option<T> {
    serde_json::from_str(object.get(key)?.get()).ok()
}

fn tool_call(raw: &RawValue) -> Option<OllamaToolCall> {
    let function: Object = member(&serde_json::from_str(raw.get()).ok()?, "function")?;
    Some(OllamaToolCall {
        name: member(&function, "name").unwrap_or_default(),
        arguments: function
            .get("arguments")
            .map_or("{}", |arguments| arguments.get())
            .to_owned(),
    })
}

pub fn parse_ollama_line(line: &str) -> Option<OllamaLine> {
    let top: Object = serde_json::from_str(line).ok()?;
    let message: Option<Object> = member(&top, "message");
    let text = message
        .as_ref()
        .and_then(|message| member::<String>(message, "content"))
        .filter(|text| !text.is_empty());
    let tool_calls = message
        .as_ref()
        .and_then(|message| member::<Vec<Box<RawValue>>>(message, "tool_calls"))
        .unwrap_or_default()
        .iter()
        .filter_map(|raw| tool_call(raw))
        .collect();
    Some(OllamaLine {
        text,
        tool_calls,
        input_tokens: member(&top, "prompt_eval_count").unwrap_or(0),
        output_tokens: member(&top, "eval_count").unwrap_or(0),
        done_reason: member(&top, "done_reason"),
    })
}
