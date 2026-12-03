use serde_json::{Map, Value};

use crate::types::{Cost, StopReason, Usage};

const REASONING_FIELDS: [&str; 3] = ["reasoning_content", "reasoning", "reasoning_text"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolCallDelta {
    Start {
        api_index: i64,
        id: String,
        name: String,
    },
    Arguments {
        api_index: i64,
        arguments: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReasoningDetail {
    pub tool_call_id: String,
    pub detail_json: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chunk {
    pub usage: Option<Usage>,
    pub stop_reason: Option<StopReason>,
    pub tool_calls: Vec<ToolCallDelta>,
    pub reasoning_details: Vec<ReasoningDetail>,
    pub has_tool_calls_key: bool,
    pub text_delta: String,
    pub thinking_delta: String,
    pub signature_field: String,
    pub error: Option<String>,
}

pub fn calculate_cost(usage: &Usage, rates: &Cost) -> Cost {
    let per_million = |tokens: u64, rate: f64| tokens as f64 / 1_000_000.0 * rate;
    let mut cost = Cost {
        input: per_million(usage.input_tokens, rates.input),
        output: per_million(usage.output_tokens, rates.output),
        cache_read: per_million(usage.cache_read_tokens, rates.cache_read),
        cache_write: per_million(usage.cache_write_tokens, rates.cache_write),
        total: 0.0,
    };
    cost.total = cost.input + cost.output + cost.cache_read + cost.cache_write;
    cost
}

pub fn parse_chunk(data: &str, current: &Usage) -> Chunk {
    let mut chunk = Chunk::default();
    if data == "[DONE]" {
        return chunk;
    }
    let Ok(Value::Object(root)) = serde_json::from_str::<Value>(data) else {
        return chunk;
    };
    if let Some(reported) = root.get("error").filter(|value| !value.is_null()) {
        let message = match reported {
            Value::String(text) => text.as_str(),
            other => other
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        };
        chunk.error = Some(match message {
            "" => format!("provider stream error: {reported}"),
            message => format!("provider stream error: {message}"),
        });
        return chunk;
    }
    if let Some(container) = root.get("usage").and_then(Value::as_object) {
        let mut usage = *current;
        parse_usage_into(container, &mut usage);
        chunk.usage = Some(usage);
    }
    let Some(choice) = root
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
        .and_then(Value::as_object)
    else {
        return chunk;
    };
    if let Some(finish) = choice.get("finish_reason").and_then(Value::as_str) {
        chunk.stop_reason = Some(stop_reason_for(finish));
    }
    let Some(delta) = choice.get("delta").and_then(Value::as_object) else {
        return chunk;
    };
    chunk.has_tool_calls_key = delta.contains_key("tool_calls");
    chunk.tool_calls = parse_tool_calls(delta);
    chunk.reasoning_details = parse_reasoning_details(delta);
    if !chunk.has_tool_calls_key {
        if let Some((field, value)) = REASONING_FIELDS
            .iter()
            .find_map(|field| non_empty(delta, field).map(|value| (*field, value)))
        {
            chunk.signature_field = field.to_owned();
            chunk.thinking_delta = value.to_owned();
        } else if let Some(content) = non_empty(delta, "content") {
            chunk.text_delta = content.to_owned();
        }
    }
    chunk
}

fn non_empty<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
}

pub(crate) fn as_int(value: Option<&Value>) -> Option<i64> {
    value.and_then(Value::as_f64).map(|number| number as i64)
}

pub(crate) fn tokens(value: Option<&Value>) -> Option<u64> {
    as_int(value).map(|number| number.max(0) as u64)
}

fn parse_usage_into(container: &Map<String, Value>, usage: &mut Usage) {
    if let Some(value) = tokens(container.get("prompt_tokens")) {
        usage.input_tokens = value;
    }
    if let Some(cached) = container
        .get("prompt_tokens_details")
        .and_then(Value::as_object)
        .and_then(|details| tokens(details.get("cached_tokens")))
    {
        usage.cache_read_tokens = cached;
        if usage.input_tokens > cached {
            usage.input_tokens -= cached;
        }
    }
    usage.output_tokens = tokens(container.get("completion_tokens")).unwrap_or(0);
    if let Some(value) = tokens(container.get("total_tokens")) {
        usage.total_tokens = value;
    }
}

fn stop_reason_for(finish: &str) -> StopReason {
    match finish {
        "length" => StopReason::Length,
        "tool_calls" => StopReason::ToolUse,
        "content_filter" => StopReason::Error,
        _ => StopReason::Stop,
    }
}

fn parse_tool_calls(delta: &Map<String, Value>) -> Vec<ToolCallDelta> {
    let Some(list) = delta.get("tool_calls").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for call in list.iter().filter_map(Value::as_object) {
        let api_index = as_int(call.get("index")).unwrap_or(0);
        let function = call.get("function").and_then(Value::as_object);
        if let Some(id) = non_empty(call, "id") {
            let name = function
                .and_then(|function| function.get("name"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            out.push(ToolCallDelta::Start {
                api_index,
                id: id.to_owned(),
                name: name.to_owned(),
            });
        }
        if let Some(arguments) = function.and_then(|function| non_empty(function, "arguments")) {
            out.push(ToolCallDelta::Arguments {
                api_index,
                arguments: arguments.to_owned(),
            });
        }
    }
    out
}

fn parse_reasoning_details(delta: &Map<String, Value>) -> Vec<ReasoningDetail> {
    let Some(list) = delta.get("reasoning_details").and_then(Value::as_array) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(Value::as_object)
        .filter(|detail| detail.get("type").and_then(Value::as_str) == Some("reasoning.encrypted"))
        .filter_map(|detail| {
            let id = non_empty(detail, "id")?;
            let data = non_empty(detail, "data")?;
            Some(ReasoningDetail {
                tool_call_id: id.to_owned(),
                detail_json: format!(
                    r#"{{"type":"reasoning.encrypted","id":{},"data":{}}}"#,
                    Value::from(id),
                    Value::from(data)
                ),
            })
        })
        .collect()
}
