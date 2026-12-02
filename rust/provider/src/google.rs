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
    if options.thinking_enabled && model.reasoning {
        let mut thinking = Map::new();
        thinking.insert("includeThoughts".into(), json!(true));
        match options.thinking_effort.as_deref().filter(|e| !e.is_empty()) {
            Some(level) => {
                thinking.insert("thinkingLevel".into(), json!(level));
            }
            None => {
                if let Some(budget) = options.thinking_budget_tokens {
                    thinking.insert("thinkingBudget".into(), json!(budget));
                }
            }
        }
        generation.insert("thinkingConfig".into(), Value::Object(thinking));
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
