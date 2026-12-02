use oxap_provider_catalog::{Catalog, EnvironmentValue};
use serde_json::{json, Map, Value};

use crate::responses::{input_image, user_item};
use crate::{replayable_tool_arguments, ContentPart, Context, Message, Model};

pub const AZURE_OPENAI_RESPONSES_API: &str = "azure-openai-responses";
pub const AZURE_RESOURCE_NAME_ENV: &str = "AZURE_RESOURCE_NAME";

pub fn build_azure_body(model: &Model, context: &Context, max_tokens: Option<u32>) -> Value {
    let mut body = Map::new();
    body.insert("model".into(), json!(model.id));
    if !context.tools.is_empty() {
        let tools = context
            .tools
            .iter()
            .map(|tool| {
                let parameters = match &tool.parameters {
                    Value::Null => json!({}),
                    other => other.clone(),
                };
                json!({
                    "type": "function",
                    "name": tool.name,
                    "description": tool.description,
                    "strict": true,
                    "parameters": parameters,
                })
            })
            .collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    body.insert("stream".into(), json!(true));
    let limit = max_tokens.unwrap_or(model.max_tokens);
    body.insert("max_output_tokens".into(), json!(limit));

    let mut input = Vec::new();
    if let Some(prompt) = context.system_prompt.as_deref().filter(|p| !p.is_empty()) {
        input.push(json!({"role": "system", "content": prompt}));
    }
    for message in &context.messages {
        match message {
            Message::User(user) => input.push(user_item(user)),
            Message::Assistant(assistant) => {
                for part in &assistant.parts {
                    match part {
                        ContentPart::Text(text) => input.push(
                            json!({"type": "message", "role": "assistant", "content": text.text}),
                        ),
                        ContentPart::ToolCall(call) => input.push(json!({
                            "type": "function_call",
                            "call_id": call.id,
                            "name": call.name,
                            "arguments": replayable_tool_arguments(&call.arguments),
                        })),
                        _ => {}
                    }
                }
            }
            Message::ToolResult(result) => {
                let output: Vec<&str> = result
                    .parts
                    .iter()
                    .filter_map(|part| match part {
                        ContentPart::Text(text) => Some(text.text.as_str()),
                        _ => None,
                    })
                    .collect();
                input.push(json!({
                    "type": "function_call_output",
                    "call_id": result.tool_call_id,
                    "output": output.join("\n"),
                }));
                for part in &result.parts {
                    if let ContentPart::Image(image) = part {
                        input.push(json!({"type": "message", "role": "user",
                                          "content": [input_image(image)]}));
                    }
                }
            }
        }
    }
    body.insert("input".into(), Value::Array(input));
    Value::Object(body)
}

pub fn azure_request_url(model: &Model, env: &[EnvironmentValue]) -> Option<String> {
    let lookup = |names: &[&str]| {
        env.iter()
            .find(|held| names.contains(&held.name.as_str()) && !held.value.is_empty())
            .map(|held| held.value.clone())
    };
    let base_names: Vec<&str> = Catalog::embedded()
        .base_url_env("azure")
        .iter()
        .map(String::as_str)
        .collect();
    let base = model
        .base_url
        .clone()
        .filter(|base| !base.is_empty())
        .or_else(|| lookup(&base_names))
        .or_else(|| {
            lookup(&[AZURE_RESOURCE_NAME_ENV])
                .map(|resource| format!("https://{resource}.openai.azure.com"))
        })?;
    let base = base.trim_end_matches('/');
    let root = ["/openai/v1/responses", "/openai/v1", "/openai"]
        .iter()
        .find_map(|suffix| base.strip_suffix(suffix))
        .unwrap_or(base);
    Some(format!("{root}/openai/v1/responses"))
}

pub fn build_azure_headers(
    api_key: &str,
    model_headers: &[(String, String)],
) -> Vec<(String, String)> {
    let mut out = vec![
        ("api-key".to_owned(), api_key.to_owned()),
        ("content-type".to_owned(), "application/json".to_owned()),
    ];
    for (name, value) in model_headers {
        if !out.iter().any(|(set, _)| set.eq_ignore_ascii_case(name)) {
            out.push((name.clone(), value.clone()));
        }
    }
    out
}
