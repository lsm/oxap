use oxap_inference_serve::{
    parse_model_ref, CreateRequest, ModelRef, Prepared, CODE_INVALID_REQUEST,
    CODE_UNSUPPORTED_FEATURE,
};
use oxap_provider::{Message, ToolChoice, UserContent};

const MISPLACED: &str = "a reasoning or tool_call part belongs to an assistant message, a tool_result to a user or tool message, and a tool-role message must carry one";
const INLINE_IMAGE: &str = "this endpoint forwards only inline images in user or tool messages";

fn request(extra: &str) -> CreateRequest {
    let base = r#""model_ref":"deepseek/openai-chat-completions@deepseek-v4-pro","messages":[{"role":"user","content":"hi"}]"#;
    serde_json::from_str(&format!("{{{base}{extra}}}")).unwrap()
}

fn refusal(request: &CreateRequest) -> (&'static str, String) {
    match request.prepare() {
        Err(refused) => refused,
        Ok(_) => panic!("prepared, want a refusal"),
    }
}

fn prepared(request: &CreateRequest) -> Prepared {
    match request.prepare() {
        Ok(prepared) => prepared,
        Err(refused) => panic!("refused {refused:?}, want prepared"),
    }
}

#[test]
fn parse_model_ref_names_the_profiles_wires_and_nothing_else() {
    let cases = [
        (
            "deepseek/openai-chat-completions@deepseek-v4-pro",
            ("deepseek", "openai-completions", "deepseek-v4-pro"),
        ),
        (
            "anthropic/anthropic-messages@claude",
            ("anthropic", "anthropic-messages", "claude"),
        ),
        (
            "openai/openai-responses@gpt-5",
            ("openai", "openai-responses", "gpt-5"),
        ),
        (
            "ollama/other:ollama-chat@llama3",
            ("ollama", "ollama", "llama3"),
        ),
        (
            "google/other:google-generative-ai@gemini-2.5-pro",
            ("google", "google-generative-ai", "gemini-2.5-pro"),
        ),
        (
            "google/other:google-gemini-cli@gemini-2.5-pro",
            ("google", "google-gemini-cli", "gemini-2.5-pro"),
        ),
    ];
    for (reference, (provider_id, wire, model_id)) in cases {
        let want = ModelRef {
            provider_id: provider_id.into(),
            wire: wire.into(),
            model_id: model_id.into(),
        };
        assert_eq!(parse_model_ref(reference), Some(want), "{reference}");
    }
    for reference in [
        "noslash",
        "/openai-chat-completions@m",
        "deepseek/openai-completions@m",
        "deepseek/openai-chat-completions@",
        "deepseek/@m",
        "ollama/other:@m",
    ] {
        assert_eq!(parse_model_ref(reference), None, "{reference}");
    }
}

#[test]
fn a_create_naming_a_field_this_endpoint_does_not_forward_is_refused() {
    for extra in [
        r#","include_snapshot":"on_part_end""#,
        r#","stream":false"#,
        r#","top_p":0.9"#,
        r#","headers":{"x-a":"b"}"#,
        r#","output_schema":{"type":"object"}"#,
        r#","reasoning":{"enabled":true}"#,
    ] {
        assert_eq!(
            refusal(&request(extra)).0,
            CODE_UNSUPPORTED_FEATURE,
            "{extra}"
        );
    }
}

#[test]
fn the_field_refusals_follow_oxaps_order() {
    let tool = |extra: &str| {
        serde_json::from_str::<CreateRequest>(&format!(
            r#"{{"model_ref":"m","messages":[{{"role":"tool","content":"x"}}]{extra}}}"#
        ))
        .unwrap()
    };
    assert_eq!(
        refusal(&tool(r#","top_p":0.5,"output_schema":{}"#)).1,
        "this endpoint does not forward top_p"
    );
    assert_eq!(refusal(&tool(r#","output_schema":{}"#)).1, MISPLACED);
    assert_eq!(
        refusal(&request(r#","tool_choice":"sometimes","top_p":0.5"#)).0,
        CODE_INVALID_REQUEST
    );
}

#[test]
fn a_message_oapx_refuses_is_refused_in_oxaps_words() {
    let cases = [
        (r#"[{"role":"tool","content":"x"}]"#, MISPLACED),
        (
            r#"[{"role":"tool","content":[{"type":"text","text":"x"}]}]"#,
            MISPLACED,
        ),
        (
            r#"[{"role":"user","content":[{"type":"image","image":{"url":"https://x"}}]}]"#,
            INLINE_IMAGE,
        ),
        (
            r#"[{"role":"user","content":[{"type":"reasoning","reasoning":"r"}]}]"#,
            MISPLACED,
        ),
        (
            r#"[{"role":"assistant","content":[{"type":"tool_result","tool_call_id":"c","result":"r"}]}]"#,
            MISPLACED,
        ),
        (
            r#"[{"role":"tool","content":[{"type":"tool_result","tool_call_id":"c","result":"r"}]},{"role":"user","content":[{"type":"image","image":{"url":"https://x"}}]}]"#,
            INLINE_IMAGE,
        ),
    ];
    for (messages, want) in cases {
        let request: CreateRequest =
            serde_json::from_str(&format!(r#"{{"model_ref":"m","messages":{messages}}}"#)).unwrap();
        assert_eq!(
            refusal(&request),
            (CODE_UNSUPPORTED_FEATURE, want.into()),
            "{messages}"
        );
    }
}

#[test]
fn a_tool_result_without_a_value_is_refused() {
    let request: CreateRequest = serde_json::from_str(
        r#"{"model_ref":"m","messages":[{"role":"tool","content":[{"type":"tool_result","tool_call_id":"c"}]}]}"#,
    )
    .unwrap();
    assert_eq!(
        refusal(&request),
        (
            CODE_UNSUPPORTED_FEATURE,
            "this endpoint cannot read the message content".into()
        )
    );
}

#[test]
fn a_malformed_tool_choice_is_an_invalid_request() {
    for extra in [r#","tool_choice":"sometimes""#, r#","tool_choice":{}"#] {
        assert_eq!(
            refusal(&request(extra)),
            (
                CODE_INVALID_REQUEST,
                "tool_choice must be auto, none, required or an object naming a function".into()
            ),
            "{extra}"
        );
    }
}

#[test]
fn a_tool_choice_is_carried_as_the_provider_reads_it() {
    let cases = [
        (r#","tool_choice":"auto""#, Some(ToolChoice::Auto)),
        (r#","tool_choice":"required""#, Some(ToolChoice::Required)),
        (
            r#","tool_choice":{"function":"read"}"#,
            Some(ToolChoice::Function("read".into())),
        ),
        (r#","tool_choice":null"#, None),
        ("", None),
    ];
    for (extra, want) in cases {
        assert_eq!(prepared(&request(extra)).tool_choice, want, "{extra}");
    }
}

#[test]
fn a_null_output_schema_or_reasoning_is_absent_rather_than_refused() {
    prepared(&request(r#","output_schema":null,"reasoning":null"#));
}

#[test]
fn only_the_drafts_degrade_key_downgrades_a_snapshot_policy() {
    let snapshot = r#","include_snapshot":"on_part_end""#;
    prepared(&request(&format!(
        r#"{snapshot},"allow_degraded_features":["inference.snapshot"]"#
    )));
    assert_eq!(
        refusal(&request(&format!(
            r#"{snapshot},"allow_degraded_features":["include_snapshot"]"#
        )))
        .0,
        CODE_UNSUPPORTED_FEATURE
    );
}

#[test]
fn every_system_and_developer_message_joins_the_system_prompt_as_oxap_joins_them() {
    let request: CreateRequest = serde_json::from_str(
        r#"{"model_ref":"m","messages":[{"role":"system","content":"be brief"},{"role":"user","content":"hi"},{"role":"developer","content":[{"type":"text","text":"use tools"}]}],"tools":[{"name":"read","input_schema":{"type":"object"}}]}"#,
    )
    .unwrap();
    let conversation = prepared(&request).conversation;
    assert_eq!(
        conversation.system_prompt.as_deref(),
        Some("be brief\n\nuse tools")
    );
    assert_eq!(
        conversation.messages,
        vec![Message::User(UserContent::Text("hi".into()))]
    );
    assert_eq!(conversation.tools.len(), 1);
    assert_eq!(conversation.tools[0].name, "read");
    assert_eq!(
        conversation.tools[0].parameters,
        serde_json::json!({"type":"object"})
    );
}
