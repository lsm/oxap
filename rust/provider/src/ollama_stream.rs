use std::collections::HashMap;

use oxap_provider_catalog::{request_url_for_base, Catalog, EnvironmentValue};
use serde_json::value::RawValue;

use crate::chunk::calculate_cost;
use crate::events::{AssistantBlock, AssistantMessage, Event};
use crate::types::{Model, StopReason, TextPart, ToolCall, Usage};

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

pub(crate) struct OllamaStream {
    model: Model,
    now: Box<dyn Fn() -> i64>,
    usage: Usage,
    stop_reason: StopReason,
    completed: Vec<AssistantBlock>,
    text: String,
    calls: usize,
}

impl OllamaStream {
    pub(crate) fn new(model: Model, now: impl Fn() -> i64 + 'static) -> Self {
        OllamaStream {
            model,
            now: Box::new(now),
            usage: Usage::default(),
            stop_reason: StopReason::Stop,
            completed: Vec::new(),
            text: String::new(),
            calls: 0,
        }
    }

    pub(crate) fn start(&self) -> Event {
        Event::Start {
            partial: self.partial(Vec::new()),
        }
    }

    pub(crate) fn push(&mut self, line: &[u8], out: &mut Vec<Event>) {
        let Some(line) = std::str::from_utf8(line).ok().and_then(parse_ollama_line) else {
            return;
        };
        if line.input_tokens > 0 {
            self.usage.input_tokens = line.input_tokens;
        }
        if line.output_tokens > 0 {
            self.usage.output_tokens = line.output_tokens;
        }
        if let Some(stop) = line.stop_reason() {
            self.stop_reason = stop;
        }
        if let Some(delta) = line.text {
            let content_index = self.completed.len();
            if self.text.is_empty() {
                out.push(Event::TextStart {
                    content_index,
                    partial: self.partial(Vec::new()),
                });
            }
            self.text.push_str(&delta);
            out.push(Event::TextDelta {
                content_index,
                delta,
                partial: self.partial(Vec::new()),
            });
        }
        for call in line.tool_calls {
            self.close_text(out);
            self.calls += 1;
            let content_index = self.completed.len();
            let tool_call = ToolCall {
                id: format!("{}_{}_{}", call.name, (self.now)(), self.calls),
                name: call.name,
                arguments: call.arguments,
                thought_signature: None,
            };
            out.push(Event::ToolCallStart {
                content_index,
                id: tool_call.id.clone(),
                name: tool_call.name.clone(),
                partial: self.partial(Vec::new()),
            });
            out.push(Event::ToolCallDelta {
                content_index,
                delta: tool_call.arguments.clone(),
                partial: self.partial(Vec::new()),
            });
            self.completed
                .push(AssistantBlock::ToolCall(tool_call.clone()));
            out.push(Event::ToolCallEnd {
                content_index,
                tool_call,
                partial: self.partial(Vec::new()),
            });
        }
    }

    pub(crate) fn finish(mut self, out: &mut Vec<Event>) {
        self.close_text(out);
        if self.calls > 0 {
            self.stop_reason = StopReason::ToolUse;
        }
        self.usage.total_tokens = self.usage.input_tokens + self.usage.output_tokens;
        self.usage.cost = calculate_cost(&self.usage, &self.model.cost);
        if self.completed.is_empty() {
            self.completed
                .push(AssistantBlock::Text(TextPart::default()));
        }
        let content = std::mem::take(&mut self.completed);
        out.push(Event::Done {
            message: self.partial(content),
        });
    }

    fn close_text(&mut self, out: &mut Vec<Event>) {
        if self.text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.text);
        self.completed
            .push(AssistantBlock::Text(TextPart { text: text.clone() }));
        out.push(Event::TextEnd {
            content_index: self.completed.len() - 1,
            text,
            partial: self.partial(Vec::new()),
        });
    }

    fn partial(&self, content: Vec<AssistantBlock>) -> AssistantMessage {
        AssistantMessage {
            content,
            api: self.model.api.clone(),
            provider: self.model.provider.clone(),
            model: self.model.id.clone(),
            usage: self.usage,
            stop_reason: self.stop_reason,
            timestamp: (self.now)(),
        }
    }
}
