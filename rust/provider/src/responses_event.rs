use serde_json::{Map, Value};

use crate::types::Usage;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponsesItem {
    pub item_type: String,
    pub id: Option<String>,
    pub call_id: Option<String>,
    pub name: Option<String>,
    pub arguments: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ResponsesEventKind {
    TextDelta(String),
    OutputItemAdded(ResponsesItem),
    FunctionCallArgumentsDelta {
        item_id: String,
        delta: String,
    },
    FunctionCallArgumentsDone {
        item_id: String,
        arguments: String,
    },
    ReasoningDelta(String),
    ReasoningDone,
    OutputItemDone(ResponsesItem),
    Completed {
        status: Option<String>,
        usage: Option<Usage>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResponsesEvent {
    pub kind: ResponsesEventKind,
    pub output_index: u64,
}

pub fn parse_responses_event(data: &str) -> Option<ResponsesEvent> {
    let root: Map<String, Value> = serde_json::from_str(data).ok()?;
    let text = |key: &str| string(root.get(key));
    let kind = match root.get("type")?.as_str()? {
        "response.output_text.delta" => ResponsesEventKind::TextDelta(text("delta")?),
        "response.output_item.added" => ResponsesEventKind::OutputItemAdded(item(&root)?),
        "response.function_call_arguments.delta" => {
            ResponsesEventKind::FunctionCallArgumentsDelta {
                item_id: text("item_id")?,
                delta: text("delta")?,
            }
        }
        "response.function_call_arguments.done" => ResponsesEventKind::FunctionCallArgumentsDone {
            item_id: text("item_id")?,
            arguments: text("arguments")?,
        },
        "response.reasoning.delta" => ResponsesEventKind::ReasoningDelta(text("delta")?),
        "response.reasoning.done" => ResponsesEventKind::ReasoningDone,
        "response.output_item.done" => ResponsesEventKind::OutputItemDone(item(&root)?),
        "response.completed" => completed(root.get("response").and_then(Value::as_object)),
        _ => return None,
    };
    Some(ResponsesEvent {
        kind,
        output_index: root
            .get("output_index")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    })
}

fn string(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

fn item(root: &Map<String, Value>) -> Option<ResponsesItem> {
    let item = root.get("item")?.as_object()?;
    Some(ResponsesItem {
        item_type: string(item.get("type")).unwrap_or_default(),
        id: string(item.get("id")),
        call_id: string(item.get("call_id")),
        name: string(item.get("name")),
        arguments: string(item.get("arguments")),
    })
}

fn completed(response: Option<&Map<String, Value>>) -> ResponsesEventKind {
    let usage = response
        .and_then(|response| response.get("usage"))
        .and_then(Value::as_object)
        .map(|usage| {
            let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
            let (input_tokens, output_tokens) = (count("input_tokens"), count("output_tokens"));
            Usage {
                input_tokens,
                output_tokens,
                total_tokens: input_tokens + output_tokens,
                ..Usage::default()
            }
        });
    ResponsesEventKind::Completed {
        status: response.and_then(|response| string(response.get("status"))),
        usage,
    }
}
