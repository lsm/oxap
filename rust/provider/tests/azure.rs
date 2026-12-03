use oxap_provider::{
    azure_request_url, build_azure_body, build_azure_headers, AssistantContent, ContentPart,
    Context, ImagePart, Message, Model, StopReason, TextPart, ThinkingPart, Tool, ToolCall,
    ToolResult, UserContent, AZURE_OPENAI_RESPONSES_API,
};
use oxap_provider_catalog::EnvironmentValue;
use serde_json::json;

fn model(base_url: Option<&str>) -> Model {
    Model {
        id: "gpt-4o".into(),
        name: "gpt-4o".into(),
        api: AZURE_OPENAI_RESPONSES_API.into(),
        provider: "azure".into(),
        base_url: base_url.map(Into::into),
        reasoning: true,
        max_tokens: 16,
        ..Model::default()
    }
}

fn image() -> ContentPart {
    ContentPart::Image(ImagePart {
        data: "aGk=".into(),
        media_type: "image/png".into(),
    })
}

fn text(value: &str) -> ContentPart {
    ContentPart::Text(TextPart { text: value.into() })
}

fn context() -> Context {
    Context {
        system_prompt: Some("be brief".into()),
        tools: vec![Tool {
            name: "Read".into(),
            description: "read".into(),
            parameters: json!({"type": "object"}),
        }],
        messages: vec![
            Message::User(UserContent::Text("hello".into())),
            Message::User(UserContent::Parts(vec![text("what is this"), image()])),
            Message::Assistant(AssistantContent {
                parts: vec![
                    ContentPart::Thinking(ThinkingPart {
                        thinking: "hidden".into(),
                        ..ThinkingPart::default()
                    }),
                    text("looking"),
                    ContentPart::ToolCall(ToolCall {
                        id: "call-1".into(),
                        name: "Read".into(),
                        arguments: "not json".into(),
                        thought_signature: None,
                    }),
                ],
                stop_reason: StopReason::ToolUse,
                api: AZURE_OPENAI_RESPONSES_API.into(),
                provider: "azure".into(),
                model: "gpt-4o".into(),
            }),
            Message::ToolResult(ToolResult {
                tool_call_id: "call-1".into(),
                tool_name: "Read".into(),
                parts: vec![text("line one"), image(), text("line two")],
                is_error: false,
                ..ToolResult::default()
            }),
        ],
    }
}

#[test]
fn an_azure_body_carries_strict_tools_a_system_prompt_and_every_message_kind_in_order() {
    let image_url = "data:image/png;base64,aGk=";
    assert_eq!(
        build_azure_body(&model(None), &context(), None),
        json!({
            "model": "gpt-4o",
            "tools": [{"type": "function", "name": "Read", "description": "read",
                       "strict": true, "parameters": {"type": "object"}}],
            "stream": true,
            "max_output_tokens": 16,
            "input": [
                {"role": "system", "content": "be brief"},
                {"type": "message", "role": "user", "content": "hello"},
                {"type": "message", "role": "user", "content": [
                    {"type": "input_text", "text": "what is this"},
                    {"type": "input_image", "image_url": image_url},
                ]},
                {"type": "message", "role": "assistant", "content": "looking"},
                {"type": "function_call", "call_id": "call-1", "name": "Read",
                 "arguments": "{}"},
                {"type": "function_call_output", "call_id": "call-1",
                 "output": "line one\nline two"},
                {"type": "message", "role": "user", "content": [
                    {"type": "input_image", "image_url": image_url},
                ]},
            ],
        })
    );
}

#[test]
fn an_azure_body_takes_the_caller_limit_and_omits_an_empty_prompt_and_no_tools() {
    let context = Context {
        system_prompt: Some(String::new()),
        messages: vec![Message::User(UserContent::Text("hi".into()))],
        ..Context::default()
    };
    assert_eq!(
        build_azure_body(&model(None), &context, Some(99)),
        json!({
            "model": "gpt-4o",
            "stream": true,
            "max_output_tokens": 99,
            "input": [{"type": "message", "role": "user", "content": "hi"}],
        })
    );
}

#[test]
fn an_azure_tool_without_a_schema_is_sent_an_empty_object() {
    let context = Context {
        tools: vec![Tool {
            name: "Ping".into(),
            description: "ping".into(),
            parameters: serde_json::Value::Null,
        }],
        ..Context::default()
    };
    let body = build_azure_body(&model(None), &context, None);
    assert_eq!(body["tools"][0]["parameters"], json!({}));
    assert_eq!(body["tools"][0]["strict"], json!(true));
}

fn env(pairs: &[(&str, &str)]) -> Vec<EnvironmentValue> {
    pairs
        .iter()
        .map(|(name, value)| EnvironmentValue::new(*name, *value))
        .collect()
}

#[test]
fn the_azure_url_prefers_the_model_base_then_the_base_env_then_the_resource_name() {
    let full = env(&[
        ("AZURE_OPENAI_BASE_URL", "https://env.example"),
        ("AZURE_RESOURCE_NAME", "acme"),
    ]);
    let cases = [
        (
            Some("https://model.example"),
            &full[..],
            Some("https://model.example/openai/v1/responses"),
        ),
        (
            Some(""),
            &full[..],
            Some("https://env.example/openai/v1/responses"),
        ),
        (
            None,
            &full[1..],
            Some("https://acme.openai.azure.com/openai/v1/responses"),
        ),
        (None, &[][..], None),
    ];
    for (base, env, want) in cases {
        assert_eq!(
            azure_request_url(&model(base), env).as_deref(),
            want,
            "{base:?}"
        );
    }
}

#[test]
fn the_azure_url_drops_trailing_slashes_and_keeps_a_suffix_already_present() {
    let want = "https://model.example/openai/v1/responses";
    for base in [
        "https://model.example/",
        "https://model.example///",
        "https://model.example/openai",
        "https://model.example/openai/v1",
        "https://model.example/openai/v1/",
        "https://model.example/openai/v1/responses",
        "https://model.example/openai/v1/responses/",
    ] {
        assert_eq!(
            azure_request_url(&model(Some(base)), &[]).as_deref(),
            Some(want),
            "{base}"
        );
    }
}

#[test]
fn azure_headers_send_the_key_as_api_key_and_add_a_model_header_only_once() {
    let headers = build_azure_headers(
        "secret",
        &[
            ("API-KEY".into(), "other".into()),
            ("x-extra".into(), "1".into()),
        ],
    );
    assert_eq!(
        headers,
        vec![
            ("api-key".to_owned(), "secret".to_owned()),
            ("content-type".to_owned(), "application/json".to_owned()),
            ("x-extra".to_owned(), "1".to_owned()),
        ]
    );
}
