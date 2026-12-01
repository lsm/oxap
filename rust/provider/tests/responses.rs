use oxap_provider::{
    build_responses_body, AssistantContent, CompatOptions, ContentPart, Context, ImagePart,
    Message, Model, ResponsesOptions, StopReason, TextPart, ThinkingPart, Tool, ToolCall,
    ToolResult, UserContent,
};
use serde_json::{json, Value};

fn openai(id: &str, name: &str) -> Model {
    Model {
        id: id.into(),
        name: name.into(),
        api: "openai-responses".into(),
        provider: "openai".into(),
        base_url: Some("https://api.openai.com/v1".into()),
        reasoning: true,
        max_tokens: 16384,
        ..Model::default()
    }
}

fn codex() -> Model {
    Model {
        api: "openai-codex-responses".into(),
        provider: "openai-codex".into(),
        base_url: Some("https://chatgpt.com/backend-api/codex".into()),
        ..openai("gpt-test", "GPT Test")
    }
}

fn generic(provider: &str) -> Model {
    Model {
        provider: provider.into(),
        base_url: Some("https://gateway.example.com".into()),
        ..openai("gpt-5", "gpt-5")
    }
}

fn prompted(prompt: &str) -> Context {
    Context {
        system_prompt: Some(prompt.into()),
        ..Context::default()
    }
}

fn with_tool() -> Context {
    Context {
        tools: vec![Tool {
            name: "file_read".into(),
            description: "Read a file".into(),
            parameters: json!({"type": "object", "properties": {}}),
        }],
        ..Context::default()
    }
}

fn text(value: &str) -> ContentPart {
    ContentPart::Text(TextPart { text: value.into() })
}

fn image() -> ContentPart {
    ContentPart::Image(ImagePart {
        data: "aGk=".into(),
        media_type: "image/png".into(),
    })
}

fn call(id: &str, arguments: &str) -> ContentPart {
    ContentPart::ToolCall(ToolCall {
        id: id.into(),
        name: "Read".into(),
        arguments: arguments.into(),
        thought_signature: None,
    })
}

fn assistant(parts: Vec<ContentPart>, stop_reason: StopReason) -> Message {
    Message::Assistant(AssistantContent {
        parts,
        stop_reason,
        api: "openai-responses".into(),
        provider: "openai".into(),
        model: "vision-test".into(),
    })
}

fn result(id: &str, parts: Vec<ContentPart>) -> Message {
    Message::ToolResult(ToolResult {
        tool_call_id: id.into(),
        tool_name: "Read".into(),
        parts,
        is_error: false,
    })
}

fn effort(body: &Value) -> Option<&str> {
    body["reasoning"]["effort"].as_str()
}

#[test]
fn a_conversation_becomes_the_responses_input_with_images_as_data_urls() {
    let model = Model {
        reasoning: false,
        base_url: Some("https://example.invalid".into()),
        max_tokens: 8192,
        ..openai("vision-test", "Vision Test")
    };
    let context = Context {
        system_prompt: Some("be concise".into()),
        messages: vec![
            Message::User(UserContent::Parts(vec![text("what is this"), image()])),
            assistant(
                vec![
                    ContentPart::Thinking(ThinkingPart {
                        thinking: "look".into(),
                        signature: String::new(),
                    }),
                    text("reading"),
                    call("call-1", "{\"path\":\"a.png\""),
                ],
                StopReason::ToolUse,
            ),
            result("call-1", vec![text("image a.png"), text("2 KB"), image()]),
            assistant(vec![text("half")], StopReason::Aborted),
            result("call-gone", vec![text("orphan")]),
            Message::User(UserContent::Text("thanks".into())),
        ],
        tools: Vec::new(),
    };
    let body = build_responses_body(&model, &context, &ResponsesOptions::default());
    let url = "data:image/png;base64,aGk=";
    assert_eq!(
        body,
        json!({
            "model": "vision-test",
            "stream": true,
            "max_output_tokens": 8192,
            "input": [
                {"role": "system", "content": "be concise"},
                {"type": "message", "role": "user", "content": [
                    {"type": "input_text", "text": "what is this"},
                    {"type": "input_image", "image_url": url},
                ]},
                {"type": "message", "role": "assistant", "content": "reading"},
                {"type": "function_call", "call_id": "call-1", "name": "Read", "arguments": "{}"},
                {"type": "function_call_output", "call_id": "call-1", "output": "image a.png\n2 KB"},
                {"type": "message", "role": "user", "content": [
                    {"type": "input_image", "image_url": url},
                ]},
                {"type": "message", "role": "user", "content": "thanks"},
            ],
        })
    );
}

#[test]
fn a_codex_body_carries_instructions_and_store_but_no_output_limit() {
    let body = build_responses_body(&codex(), &Context::default(), &ResponsesOptions::default());
    assert_eq!(body["instructions"], "You are a helpful coding assistant.");
    assert_eq!(body["store"], false);
    assert!(body.get("max_output_tokens").is_none());
    assert_eq!(body["input"], json!([]));

    let body = build_responses_body(
        &codex(),
        &prompted("Use the project style."),
        &ResponsesOptions::default(),
    );
    assert_eq!(body["instructions"], "Use the project style.");
    assert_eq!(body["input"], json!([]));
}

#[test]
fn reasoning_hosts_get_a_developer_prompt_effort_summary_and_encrypted_content() {
    let options = ResponsesOptions {
        reasoning_enabled: true,
        reasoning_effort: Some("high".into()),
        ..ResponsesOptions::default()
    };
    let body = build_responses_body(&openai("o3", "o3"), &prompted("hi"), &options);
    assert_eq!(
        body["reasoning"],
        json!({"effort": "high", "summary": "auto"})
    );
    assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
    assert_eq!(body["store"], false);
    assert_eq!(
        body["input"][0],
        json!({"role": "developer", "content": "hi"})
    );

    let summarised = ResponsesOptions {
        reasoning_summary: Some("detailed".into()),
        ..options
    };
    let body = build_responses_body(&generic("gateway"), &prompted("hi"), &summarised);
    assert!(body.get("reasoning").is_none());
    assert!(body.get("store").is_none());
    assert_eq!(body["input"][0]["role"], "system");

    let storing = Model {
        compat: Some(CompatOptions {
            supports_store: Some(true),
            ..CompatOptions::default()
        }),
        ..generic("gateway")
    };
    let body = build_responses_body(&storing, &Context::default(), &summarised);
    assert_eq!(body["store"], false);
}

#[test]
fn reasoning_effort_is_normalised_the_way_openai_accepts_it() {
    let enabled = |effort: &str| ResponsesOptions {
        reasoning_enabled: true,
        reasoning_effort: Some(effort.into()),
        ..ResponsesOptions::default()
    };
    let gpt5 = openai("gpt-5", "gpt-5");
    let body =
        |options: &ResponsesOptions| build_responses_body(&gpt5, &Context::default(), options);
    assert_eq!(effort(&body(&enabled("minimal"))), Some("low"));
    assert_eq!(effort(&body(&enabled("off"))), None);
    assert_eq!(body(&enabled("off"))["reasoning"]["summary"], "auto");
    assert_eq!(effort(&body(&enabled(""))), Some("medium"));
    let none_disabled = ResponsesOptions {
        reasoning_enabled: false,
        ..enabled("none")
    };
    assert_eq!(effort(&body(&none_disabled)), Some("none"));
    let disabled = ResponsesOptions {
        reasoning_enabled: false,
        ..enabled("high")
    };
    assert_eq!(effort(&body(&disabled)), None);
}

#[test]
fn a_gpt5_named_model_without_reasoning_gets_the_juice_message() {
    let disabled = ResponsesOptions {
        reasoning_enabled: false,
        ..ResponsesOptions::default()
    };
    let juice = |model: &Model| {
        build_responses_body(model, &prompted("You are helpful."), &disabled)["input"][1].clone()
    };
    assert_eq!(
        juice(&openai("gpt-5", "gpt-5-turbo")),
        json!({"role": "developer", "content": "# Juice: 0 !important"})
    );
    let proxied = Model {
        base_url: Some("https://proxy.example.com".into()),
        ..openai("gpt-5", "gpt-5-turbo")
    };
    assert_eq!(
        juice(&proxied),
        json!({"role": "system", "content": "# Juice: 0 !important"})
    );
    assert_eq!(juice(&openai("gpt-4o", "gpt-4o")), Value::Null);
    let body = build_responses_body(
        &openai("gpt-5", "gpt-5-turbo"),
        &prompted("You are helpful."),
        &ResponsesOptions::default(),
    );
    assert_eq!(body["input"].as_array().map(Vec::len), Some(1));
    assert_eq!(effort(&body), Some("medium"));
}

#[test]
fn tools_are_strict_false_only_where_the_endpoint_honours_it() {
    let tool = |model: &Model| {
        build_responses_body(model, &with_tool(), &ResponsesOptions::default())["tools"][0].clone()
    };
    assert_eq!(
        tool(&codex()),
        json!({"type": "function", "name": "file_read", "description": "Read a file",
               "strict": false, "parameters": {"type": "object", "properties": {}}})
    );
    assert!(tool(&openai("gpt-5", "gpt-5")).get("strict").is_some());
    assert!(tool(&generic("gateway")).get("strict").is_none());
    let partial = Model {
        compat: Some(CompatOptions {
            supports_anthropic_cache_ttl: Some(true),
            ..CompatOptions::default()
        }),
        ..generic("gateway")
    };
    assert!(tool(&partial).get("strict").is_none());
    let opted_in = Model {
        compat: Some(CompatOptions {
            supports_strict_mode: Some(true),
            ..CompatOptions::default()
        }),
        ..generic("gateway")
    };
    assert_eq!(tool(&opted_in)["strict"], false);
}

#[test]
fn a_tool_without_a_schema_is_sent_an_empty_object() {
    let context = Context {
        tools: vec![Tool {
            name: "ping".into(),
            description: "Ping".into(),
            parameters: Value::Null,
        }],
        ..Context::default()
    };
    let body = build_responses_body(&codex(), &context, &ResponsesOptions::default());
    assert_eq!(body["tools"][0]["parameters"], json!({}));
}
