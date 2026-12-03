use oxap_provider::{
    build_openai_body, from_claude_code_name, mistral_tool_id, normalize_tool_id, pre_transform,
    AssistantContent, CompatOptions, ContentPart, Context, Message, Model, StopReason,
    StreamOptions, TextPart, ThinkingPart, Tool, ToolCall, ToolResult, TransformConfig,
    UserContent,
};
use serde_json::{json, Value};

fn assistant(api: &str, provider: &str, model: &str, parts: Vec<ContentPart>) -> Message {
    Message::Assistant(AssistantContent {
        parts,
        stop_reason: StopReason::ToolUse,
        api: api.into(),
        provider: provider.into(),
        model: model.into(),
    })
}

fn local_assistant(parts: Vec<ContentPart>) -> Message {
    assistant("openai-completions", "local", "local-model", parts)
}

fn call(id: &str, name: &str) -> ContentPart {
    ContentPart::ToolCall(ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: "{}".into(),
        thought_signature: None,
    })
}

fn text(text: &str) -> ContentPart {
    ContentPart::Text(TextPart { text: text.into() })
}

fn result(id: &str, name: &str) -> Message {
    Message::ToolResult(ToolResult {
        tool_call_id: id.into(),
        tool_name: name.into(),
        parts: vec![text("ok")],
        is_error: false,
        ..ToolResult::default()
    })
}

fn user(text: &str) -> Message {
    Message::User(UserContent::Text(text.into()))
}

fn local_config(insert_synthetic_result: bool) -> TransformConfig {
    TransformConfig {
        target_api: "openai-completions".into(),
        target_provider: "local".into(),
        target_model_id: "local-model".into(),
        insert_synthetic_result,
        ..TransformConfig::default()
    }
}

fn fixture() -> Vec<Message> {
    vec![
        local_assistant(vec![call("tc_1", "bash"), call("tc_2", "read")]),
        result("tc_1", "bash"),
        user("next"),
    ]
}

fn tool_call_id(message: &Message, index: usize) -> &str {
    match message {
        Message::Assistant(a) => match &a.parts[index] {
            ContentPart::ToolCall(call) => &call.id,
            other => panic!("part {index} = {other:?}, want a tool call"),
        },
        other => panic!("{other:?}, want an assistant"),
    }
}

fn result_id(message: &Message) -> &str {
    match message {
        Message::ToolResult(result) => &result.tool_call_id,
        other => panic!("{other:?}, want a tool result"),
    }
}

#[test]
fn a_tool_id_is_stripped_at_the_pipe_truncated_and_sanitized() {
    assert_eq!(
        normalize_tool_id("call_123|very_long_id_suffix", 40),
        "call_123"
    );
    assert_eq!(normalize_tool_id("call+123/abc=def", 0), "call_123_abc_def");
    assert_eq!(normalize_tool_id("call_abc123", 40), "call_abc123");
    let long = normalize_tool_id("abcdefghijklmnopqrstuvwxyz1234567890ABCDEFGHIJ", 40);
    assert_eq!(long.len(), 40);
    assert_eq!(normalize_tool_id("é", 0), "__");
}

#[test]
fn a_mistral_tool_id_is_nine_deterministic_characters() {
    let first = mistral_tool_id("call_123456");
    assert_eq!(first.len(), 9);
    assert!(first.chars().all(|c| c.is_ascii_alphanumeric()));
    assert_eq!(mistral_tool_id("call_123456"), first);
    assert_ne!(mistral_tool_id("call_999999"), first);
}

#[test]
fn the_claude_code_name_match_is_case_insensitive() {
    let tool = |name: &str| Tool {
        name: name.into(),
        description: String::new(),
        parameters: Value::Null,
    };
    let tools = vec![tool("Bash"), tool("Read")];
    assert_eq!(from_claude_code_name("bash", &tools), "Bash");
    assert_eq!(from_claude_code_name("READ", &tools), "Read");
    assert_eq!(from_claude_code_name("unknown", &tools), "unknown");
    assert_eq!(from_claude_code_name("bash", &[]), "bash");
}

#[test]
fn an_unanswered_tool_call_grows_a_synthetic_error_result() {
    let out = pre_transform(&fixture(), &local_config(true));
    assert_eq!(out.len(), 4);
    assert_eq!(
        out[2],
        Message::ToolResult(ToolResult {
            tool_call_id: "tc_2".into(),
            tool_name: "read".into(),
            parts: vec![text("No result provided")],
            is_error: true,
            ..ToolResult::default()
        })
    );
    assert_eq!(out[3], user("next"));
}

#[test]
fn a_synthetic_result_is_not_inserted_when_the_caller_says_not_to() {
    assert_eq!(pre_transform(&fixture(), &local_config(false)), fixture());
}

#[test]
fn the_synthetic_result_is_flushed_before_the_next_assistant_turn() {
    let messages = vec![
        local_assistant(vec![call("tc_1", "bash")]),
        local_assistant(vec![text("done")]),
    ];
    let out = pre_transform(&messages, &local_config(true));
    assert_eq!(out.len(), 3);
    assert_eq!(result_id(&out[1]), "tc_1");
}

#[test]
fn an_aborted_or_failed_assistant_is_dropped() {
    for stop_reason in [StopReason::Aborted, StopReason::Error] {
        let messages = vec![
            user("hello"),
            Message::Assistant(AssistantContent {
                parts: vec![text("partial")],
                stop_reason,
                api: String::new(),
                provider: String::new(),
                model: String::new(),
            }),
            user("retry"),
        ];
        let out = pre_transform(&messages, &local_config(false));
        assert_eq!(out, vec![user("hello"), user("retry")]);
    }
}

#[test]
fn cross_model_thinking_becomes_text_and_its_signature_is_dropped() {
    let thinking = |thinking: &str, signature: &str| {
        ContentPart::Thinking(ThinkingPart {
            thinking: thinking.into(),
            signature: signature.into(),
        })
    };
    let messages = vec![assistant(
        "anthropic",
        "anthropic",
        "claude-3",
        vec![
            thinking("internal reasoning", "sig123"),
            thinking(" \n", ""),
            text("response"),
        ],
    )];
    let config = TransformConfig {
        target_api: "openai-completions".into(),
        target_provider: "openai".into(),
        target_model_id: "gpt-4".into(),
        ..TransformConfig::default()
    };
    let Message::Assistant(out) = &pre_transform(&messages, &config)[0] else {
        panic!("want an assistant");
    };
    assert_eq!(
        out.parts,
        vec![text("internal reasoning"), text("response")]
    );
}

#[test]
fn same_model_thinking_and_thought_signatures_are_kept() {
    let signed = ContentPart::Thinking(ThinkingPart {
        thinking: "reasoning".into(),
        signature: "sig".into(),
    });
    let thought = ContentPart::ToolCall(ToolCall {
        id: "tc_1".into(),
        name: "bash".into(),
        arguments: "{}".into(),
        thought_signature: Some("thought".into()),
    });
    let messages = vec![local_assistant(vec![signed.clone(), thought.clone()])];
    let Message::Assistant(out) = &pre_transform(&messages, &local_config(false))[0] else {
        panic!("want an assistant");
    };
    assert_eq!(out.parts, vec![signed, thought.clone()]);
    let elsewhere = vec![assistant("x", "p", "m", vec![thought])];
    let out = pre_transform(&elsewhere, &local_config(false));
    assert_eq!(
        out,
        vec![assistant("x", "p", "m", vec![call("tc_1", "bash")])]
    );
}

#[test]
fn a_tool_id_is_remapped_on_both_the_call_and_its_result() {
    let long = "call_123|very_long_suffix_that_should_be_stripped";
    let messages = vec![
        assistant("x", "p", "m", vec![call(long, "bash")]),
        result(long, "bash"),
    ];
    let config = TransformConfig {
        max_tool_id_len: 40,
        insert_synthetic_result: true,
        ..TransformConfig::default()
    };
    let out = pre_transform(&messages, &config);
    assert_eq!(out.len(), 2);
    assert_eq!(tool_call_id(&out[0], 0), "call_123");
    assert_eq!(result_id(&out[1]), "call_123");
}

#[test]
fn a_pipe_is_stripped_even_when_no_limit_is_set() {
    let messages = vec![assistant(
        "x",
        "p",
        "m",
        vec![call("call_9|worker", "bash")],
    )];
    let out = pre_transform(&messages, &TransformConfig::default());
    assert_eq!(tool_call_id(&out[0], 0), "call_9");
}

#[test]
fn an_oauth_call_takes_the_tool_s_own_spelling() {
    let messages = vec![local_assistant(vec![call("tc_1", "bash")])];
    let config = TransformConfig {
        is_oauth: true,
        insert_synthetic_result: true,
        tools: vec![Tool {
            name: "Bash".into(),
            description: String::new(),
            parameters: Value::Null,
        }],
        ..local_config(true)
    };
    let out = pre_transform(&messages, &config);
    let Message::Assistant(a) = &out[0] else {
        panic!("want an assistant");
    };
    assert_eq!(a.parts, vec![call("tc_1", "Bash")]);
    let Message::ToolResult(synthetic) = &out[1] else {
        panic!("want a synthetic result");
    };
    assert_eq!(synthetic.tool_name, "Bash");
}

fn loopback_model() -> Model {
    Model {
        id: "local-model".into(),
        api: "openai-completions".into(),
        provider: "local".into(),
        base_url: Some("http://127.0.0.1:8080/v1".into()),
        compat: Some(CompatOptions::default()),
        max_tokens: 100,
        ..Model::default()
    }
}

fn body_messages(model: &Model, messages: Vec<Message>) -> Vec<Value> {
    let context = Context {
        messages,
        ..Context::default()
    };
    let body = build_openai_body(model, &context, &StreamOptions::default());
    body["messages"].as_array().expect("messages").clone()
}

#[test]
fn the_body_carries_the_synthetic_result_for_an_unanswered_call() {
    let messages = body_messages(&loopback_model(), fixture());
    let synthetic: Vec<&Value> = messages
        .iter()
        .filter(|m| m["role"] == "tool" && m["content"] == "No result provided")
        .collect();
    assert_eq!(synthetic.len(), 1, "{messages:?}");
    assert_eq!(synthetic[0]["tool_call_id"], "tc_2");
}

#[test]
fn a_mistral_host_gets_hashed_tool_ids_in_the_body() {
    let model = Model {
        base_url: Some("https://api.mistral.ai".into()),
        ..loopback_model()
    };
    let messages = body_messages(
        &model,
        vec![
            local_assistant(vec![call("call_original", "bash")]),
            result("call_original", "bash"),
        ],
    );
    let hashed = mistral_tool_id("call_original");
    assert_eq!(messages[0]["tool_calls"][0]["id"], json!(hashed));
    assert_eq!(messages[1]["tool_call_id"], json!(hashed));
}

#[test]
fn only_an_openai_host_or_transparent_proxy_cuts_tool_ids_to_forty_bytes() {
    let long = "abcdefghijklmnopqrstuvwxyz1234567890ABCDEFGHIJ";
    let first_id = |model: &Model| {
        body_messages(
            model,
            vec![
                local_assistant(vec![call(long, "bash")]),
                result(long, "bash"),
            ],
        )[0]["tool_calls"][0]["id"]
            .clone()
    };
    let openai = Model {
        provider: "openai".into(),
        base_url: Some("https://api.openai.com".into()),
        ..loopback_model()
    };
    let proxy = Model {
        provider: "openai".into(),
        compat: Some(CompatOptions {
            supports_store: Some(true),
            supports_developer_role: Some(true),
            supports_reasoning_effort: Some(true),
            ..CompatOptions::default()
        }),
        ..loopback_model()
    };
    assert_eq!(first_id(&openai), json!(&long[..40]));
    assert_eq!(first_id(&proxy), json!(&long[..40]));
    assert_eq!(first_id(&loopback_model()), json!(long));
}
