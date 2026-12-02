use std::collections::HashMap;

use oxap_provider_catalog::{Catalog, EnvironmentValue};
use serde_json::{json, Map, Value};

use crate::ollama::{skips, tool_call_ids};
use crate::{
    pre_transform, replayable_tool_arguments, ContentPart, Context, ImagePart, Message, Model,
    StreamOptions, ToolChoice, ToolResult, TransformConfig, UserContent,
};

pub const GOOGLE_GENERATIVE_API: &str = "google-generative-ai";

pub fn build_google_body(model: &Model, context: &Context, options: &StreamOptions) -> Value {
    let messages = pre_transform(
        &context.messages,
        &TransformConfig {
            target_api: model.api.clone(),
            target_provider: model.provider.clone(),
            target_model_id: model.id.clone(),
            max_tool_id_len: 64,
            insert_synthetic_result: true,
            tools: context.tools.clone(),
            ..TransformConfig::default()
        },
    );
    let call_ids = tool_call_ids(&messages);
    let contents: Vec<Value> = messages
        .iter()
        .filter(|message| !skips(message, &call_ids))
        .map(content)
        .collect();

    let mut body = Map::new();
    body.insert("contents".into(), Value::Array(contents));
    if let Some(prompt) = context.system_prompt.as_deref().filter(|p| !p.is_empty()) {
        body.insert(
            "systemInstruction".into(),
            json!({"parts": [{"text": prompt}]}),
        );
    }
    let mut generation = Map::new();
    generation.insert(
        "maxOutputTokens".into(),
        json!(options.max_tokens.unwrap_or(model.max_tokens)),
    );
    if let Some(temperature) = options.temperature {
        generation.insert("temperature".into(), json!(temperature));
    }
    if let Some(config) = options
        .reasoning_effort
        .as_deref()
        .and_then(|level| google_thinking_config(model, level, None))
    {
        generation.insert("thinkingConfig".into(), config);
    }
    body.insert("generationConfig".into(), Value::Object(generation));
    if !context.tools.is_empty() {
        let declarations: Vec<Value> = context
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.parameters,
                })
            })
            .collect();
        body.insert(
            "tools".into(),
            json!([{"functionDeclarations": declarations}]),
        );
        if let Some(choice) = &options.tool_choice {
            let config = match choice {
                ToolChoice::Auto => json!({"mode": "AUTO"}),
                ToolChoice::None => json!({"mode": "NONE"}),
                ToolChoice::Required => json!({"mode": "ANY"}),
                ToolChoice::Function(name) => {
                    json!({"mode": "ANY", "allowed_function_names": [name]})
                }
            };
            body.insert(
                "tool_config".into(),
                json!({"function_calling_config": config}),
            );
        }
    }
    Value::Object(body)
}

pub fn google_thinking_config(
    model: &Model,
    level: &str,
    budgets: Option<&HashMap<String, u32>>,
) -> Option<Value> {
    const LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
    let rank = LEVELS.iter().position(|known| *known == level)?;
    if !model.reasoning {
        return None;
    }
    let id = model.id.as_str();
    let mut config = json!({"includeThoughts": true});
    if id.contains("3-pro") || id.contains("3-flash") {
        let names = if id.contains("3-pro") {
            ["NONE", "LOW", "LOW", "HIGH", "HIGH", "HIGH", "HIGH"]
        } else {
            ["NONE", "MINIMAL", "LOW", "MEDIUM", "HIGH", "HIGH", "HIGH"]
        };
        config["thinkingLevel"] = json!(names[rank]);
        return Some(config);
    }
    let defaults = if id.contains("2.5-pro") {
        Some(32768)
    } else if id.contains("2.5-flash") {
        Some(24576)
    } else {
        None
    };
    let budget = match budgets {
        _ if rank == 0 => None,
        Some(budgets) => budgets.get(level).copied(),
        None => defaults.map(|top| [0, 128, 2048, 8192, top, top, top][rank]),
    };
    if let Some(budget) = budget.filter(|b| *b > 0) {
        config["thinkingBudget"] = json!(budget);
    }
    Some(config)
}

fn inline_data(image: &ImagePart) -> Value {
    json!({"inlineData": {"mimeType": image.media_type, "data": image.data}})
}

fn signed(mut part: Value, signature: Option<&str>) -> Value {
    if let Some(signature) = signature.filter(|s| !s.is_empty()) {
        part["thoughtSignature"] = json!(signature);
    }
    part
}

fn content(message: &Message) -> Value {
    let (role, parts) = match message {
        Message::User(UserContent::Text(text)) => ("user", vec![json!({"text": text})]),
        Message::User(UserContent::Parts(parts)) => (
            "user",
            parts
                .iter()
                .filter_map(|part| match part {
                    ContentPart::Text(text) => Some(json!({"text": text.text})),
                    ContentPart::Image(image) => Some(inline_data(image)),
                    _ => None,
                })
                .collect(),
        ),
        Message::Assistant(assistant) => (
            "model",
            assistant
                .parts
                .iter()
                .filter_map(|part| match part {
                    ContentPart::Text(text) if !text.text.is_empty() => {
                        Some(json!({"text": text.text}))
                    }
                    ContentPart::Thinking(thinking) if !thinking.thinking.is_empty() => {
                        Some(signed(
                            json!({"text": thinking.thinking, "thought": true}),
                            Some(&thinking.signature),
                        ))
                    }
                    ContentPart::ToolCall(call) => {
                        let args: Value =
                            serde_json::from_str(replayable_tool_arguments(&call.arguments))
                                .unwrap_or_else(|_| json!({}));
                        Some(signed(
                            json!({"functionCall": {"name": call.name, "args": args}}),
                            call.thought_signature.as_deref(),
                        ))
                    }
                    _ => None,
                })
                .collect(),
        ),
        Message::ToolResult(result) => ("user", tool_result_parts(result)),
    };
    json!({"role": role, "parts": parts})
}

fn tool_result_parts(result: &ToolResult) -> Vec<Value> {
    let mut response = Map::new();
    let last_text = result.parts.iter().rev().find_map(|part| match part {
        ContentPart::Text(text) => Some(text.text.as_str()),
        _ => None,
    });
    if let Some(text) = last_text {
        response.insert("result".into(), json!(text));
    }
    if result.is_error {
        response.insert("error".into(), json!(true));
    }
    let mut parts =
        vec![json!({"functionResponse": {"name": result.tool_name, "response": response}})];
    parts.extend(result.parts.iter().filter_map(|part| match part {
        ContentPart::Image(image) => Some(inline_data(image)),
        _ => None,
    }));
    parts
}

pub fn google_request_url(model: &Model, env: &[EnvironmentValue]) -> Option<String> {
    let catalog = Catalog::embedded();
    let names = catalog.base_url_env("google");
    let base = model
        .base_url
        .clone()
        .filter(|base| !base.is_empty())
        .or_else(|| {
            env.iter()
                .find(|held| names.contains(&held.name) && !held.value.is_empty())
                .map(|held| held.value.clone())
        })
        .or_else(|| {
            catalog
                .base_url("google", &model.api, "")
                .or_else(|| catalog.default_base_url("google", ""))
                .map(str::to_owned)
        })?;
    Some(format!(
        "{base}/v1beta/models/{}:streamGenerateContent?alt=sse",
        model.id
    ))
}

pub fn build_google_headers(
    api_key: &str,
    model_headers: &[(String, String)],
) -> Vec<(String, String)> {
    let mut out = vec![
        ("content-type".to_owned(), "application/json".to_owned()),
        ("x-goog-api-key".to_owned(), api_key.to_owned()),
    ];
    for (name, value) in model_headers {
        if !out.iter().any(|(set, _)| set.eq_ignore_ascii_case(name)) {
            out.push((name.clone(), value.clone()));
        }
    }
    out
}
