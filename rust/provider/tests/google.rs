use oxap_provider::{
    build_google_body, build_google_headers, google_request_url, AssistantContent, ContentPart,
    Context, ImagePart, Message, Model, StopReason, StreamOptions, TextPart, ThinkingPart, Tool,
    ToolCall, ToolChoice, ToolResult, UserContent, GOOGLE_GENERATIVE_API,
};
use oxap_provider_catalog::EnvironmentValue;
use serde_json::json;

fn model(base_url: Option<&str>) -> Model {
    Model {
        id: "gemini-2.5-flash".into(),
        name: "gemini-2.5-flash".into(),
        api: GOOGLE_GENERATIVE_API.into(),
        provider: "google".into(),
        base_url: base_url.map(Into::into),
        max_tokens: 16,
        ..Model::default()
    }
}

fn image(data: &str) -> ContentPart {
    ContentPart::Image(ImagePart {
        data: data.into(),
        media_type: "image/png".into(),
    })
}

fn text(value: &str) -> ContentPart {
    ContentPart::Text(TextPart { text: value.into() })
}

fn assistant(parts: Vec<ContentPart>, stop_reason: StopReason) -> Message {
    Message::Assistant(AssistantContent {
        parts,
        stop_reason,
        api: GOOGLE_GENERATIVE_API.into(),
        provider: "google".into(),
        model: "gemini-2.5-flash".into(),
    })
}

fn result(id: &str, parts: Vec<ContentPart>, is_error: bool) -> Message {
    Message::ToolResult(ToolResult {
        tool_call_id: id.into(),
        tool_name: "Read".into(),
        parts,
        is_error,
    })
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
            Message::User(UserContent::Parts(vec![
                text("what is this"),
                image("aGk="),
            ])),
            assistant(vec![text("lost")], StopReason::Aborted),
            assistant(
                vec![
                    ContentPart::Thinking(ThinkingPart {
                        thinking: "pondering".into(),
                        signature: "c2ln".into(),
                    }),
                    text(""),
                    text("looking"),
                    ContentPart::ToolCall(ToolCall {
                        id: "call-1".into(),
                        name: "Read".into(),
                        arguments: "not json".into(),
                        thought_signature: Some("dHM=".into()),
                    }),
                ],
                StopReason::ToolUse,
            ),
            result(
                "call-1",
                vec![text("first"), image("cGlj"), text("last")],
                true,
            ),
            result("call-gone", vec![text("orphan")], false),
        ],
    }
}

#[test]
fn the_body_carries_every_turn_in_order_with_gemini_roles_and_parts() {
    let body = build_google_body(&model(None), &context(), &StreamOptions::default());
    assert_eq!(
        body["contents"],
        json!([
            {"role": "user", "parts": [{"text": "hello"}]},
            {"role": "user", "parts": [
                {"text": "what is this"},
                {"inlineData": {"mimeType": "image/png", "data": "aGk="}},
            ]},
            {"role": "model", "parts": [
                {"text": "pondering", "thought": true, "thoughtSignature": "c2ln"},
                {"text": "looking"},
                {"functionCall": {"name": "Read", "args": {}}, "thoughtSignature": "dHM="},
            ]},
            {"role": "user", "parts": [
                {"functionResponse": {"name": "Read", "response": {"result": "last", "error": true}}},
                {"inlineData": {"mimeType": "image/png", "data": "cGlj"}},
            ]},
        ])
    );
    assert_eq!(
        body["systemInstruction"],
        json!({"parts": [{"text": "be brief"}]})
    );
    assert_eq!(
        body["tools"],
        json!([{"functionDeclarations": [
            {"name": "Read", "description": "read", "parameters": {"type": "object"}},
        ]}])
    );
    assert_eq!(body["generationConfig"], json!({"maxOutputTokens": 16}));
    assert!(body.get("tool_config").is_none());
}

#[test]
fn the_caller_limit_and_temperature_reach_the_generation_config() {
    let options = StreamOptions {
        max_tokens: Some(64),
        temperature: Some(0.5),
        ..StreamOptions::default()
    };
    let body = build_google_body(&model(None), &Context::default(), &options);
    assert_eq!(
        body["generationConfig"],
        json!({"maxOutputTokens": 64, "temperature": 0.5})
    );
    assert!(body.get("systemInstruction").is_none());
    assert!(body.get("tools").is_none());
}

#[test]
fn each_tool_choice_becomes_a_function_calling_mode() {
    let cases = [
        (ToolChoice::Auto, json!({"mode": "AUTO"})),
        (ToolChoice::None, json!({"mode": "NONE"})),
        (ToolChoice::Required, json!({"mode": "ANY"})),
        (
            ToolChoice::Function("Read".into()),
            json!({"mode": "ANY", "allowed_function_names": ["Read"]}),
        ),
    ];
    for (choice, expected) in cases {
        let options = StreamOptions {
            tool_choice: Some(choice),
            ..StreamOptions::default()
        };
        let body = build_google_body(&model(None), &context(), &options);
        assert_eq!(
            body["tool_config"],
            json!({"function_calling_config": expected})
        );
        let without_tools = build_google_body(&model(None), &Context::default(), &options);
        assert!(without_tools.get("tool_config").is_none());
    }
}

fn reasoning_model() -> Model {
    Model {
        reasoning: true,
        ..model(None)
    }
}

fn thinking(effort: Option<&str>, budget: Option<u32>) -> StreamOptions {
    StreamOptions {
        thinking_enabled: true,
        thinking_effort: effort.map(Into::into),
        thinking_budget_tokens: budget,
        ..StreamOptions::default()
    }
}

#[test]
fn a_thinking_level_wins_over_a_budget_inside_the_generation_config() {
    let body = build_google_body(
        &reasoning_model(),
        &Context::default(),
        &thinking(Some("HIGH"), Some(2048)),
    );
    assert_eq!(
        body["generationConfig"],
        json!({
            "maxOutputTokens": 16,
            "thinkingConfig": {"includeThoughts": true, "thinkingLevel": "HIGH"},
        })
    );
    assert!(body.get("thinkingConfig").is_none());
}

#[test]
fn a_budget_is_sent_when_no_level_is_set() {
    for effort in [None, Some("")] {
        let body = build_google_body(
            &reasoning_model(),
            &Context::default(),
            &thinking(effort, Some(2048)),
        );
        assert_eq!(
            body["generationConfig"]["thinkingConfig"],
            json!({"includeThoughts": true, "thinkingBudget": 2048})
        );
    }
    let bare = build_google_body(
        &reasoning_model(),
        &Context::default(),
        &thinking(None, None),
    );
    assert_eq!(
        bare["generationConfig"]["thinkingConfig"],
        json!({"includeThoughts": true})
    );
}

#[test]
fn no_thinking_config_is_sent_unless_enabled_for_a_reasoning_model() {
    let plain_model = build_google_body(
        &model(None),
        &Context::default(),
        &thinking(Some("HIGH"), Some(2048)),
    );
    let disabled = build_google_body(
        &reasoning_model(),
        &Context::default(),
        &StreamOptions {
            thinking_enabled: false,
            ..thinking(Some("HIGH"), Some(2048))
        },
    );
    for body in [plain_model, disabled] {
        assert_eq!(body["generationConfig"], json!({"maxOutputTokens": 16}));
        assert!(body.get("thinkingConfig").is_none());
    }
}

#[test]
fn the_url_base_is_the_model_then_the_environment_then_the_catalog() {
    let env = vec![EnvironmentValue::new(
        "GOOGLE_BASE_URL",
        "https://proxy.example",
    )];
    assert_eq!(
        google_request_url(&model(Some("https://gateway.example")), &env).as_deref(),
        Some(
            "https://gateway.example/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse"
        )
    );
    assert_eq!(
        google_request_url(&model(None), &env).as_deref(),
        Some("https://proxy.example/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse")
    );
    let empty = vec![EnvironmentValue::new("GOOGLE_BASE_URL", "")];
    assert_eq!(
        google_request_url(&model(Some("")), &empty).as_deref(),
        Some("https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent?alt=sse")
    );
}

#[test]
fn the_key_goes_out_as_x_goog_api_key_and_a_model_header_never_overrides_it() {
    let headers = build_google_headers(
        "secret",
        &[
            ("X-Goog-Api-Key".into(), "other".into()),
            ("x-trace".into(), "1".into()),
        ],
    );
    assert_eq!(
        headers,
        vec![
            ("content-type".to_owned(), "application/json".to_owned()),
            ("x-goog-api-key".to_owned(), "secret".to_owned()),
            ("x-trace".to_owned(), "1".to_owned()),
        ]
    );
}
