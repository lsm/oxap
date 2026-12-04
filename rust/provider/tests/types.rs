use oxap_provider::{
    AssistantContent, ContentPart, Context, ImagePart, Message, Role, StopReason, TextPart,
    ThinkingFormat, Tool, ToolCall, ToolResult, UserContent,
};
use serde_json::json;

#[test]
fn wire_names_match_the_go_provider() {
    let roles = [
        Role::System,
        Role::Developer,
        Role::User,
        Role::Assistant,
        Role::Tool,
    ]
    .map(Role::as_str);
    assert_eq!(roles, ["system", "developer", "user", "assistant", "tool"]);

    let reasons = [
        StopReason::Stop,
        StopReason::Length,
        StopReason::ToolUse,
        StopReason::ContentFilter,
        StopReason::Aborted,
        StopReason::Error,
    ]
    .map(StopReason::as_str);
    assert_eq!(
        reasons,
        [
            "stop",
            "length",
            "tool_use",
            "content_filter",
            "aborted",
            "error"
        ]
    );

    let formats = [
        ThinkingFormat::OpenAi,
        ThinkingFormat::Zai,
        ThinkingFormat::Qwen,
    ]
    .map(ThinkingFormat::as_str);
    assert_eq!(formats, ["openai", "zai", "qwen"]);
}

#[test]
fn image_part_renders_a_base64_data_url() {
    let image = ImagePart {
        data: "aGVsbG8=".into(),
        media_type: "image/png".into(),
    };
    assert_eq!(image.data_url(), "data:image/png;base64,aGVsbG8=");
}

#[test]
fn a_tool_round_trip_is_one_context() {
    let call = ToolCall {
        id: "call_1".into(),
        name: "read".into(),
        arguments: r#"{"path":"a"}"#.into(),
        thought_signature: None,
    };
    let context = Context {
        system_prompt: Some("be brief".into()),
        tools: vec![Tool {
            name: "read".into(),
            description: "Read a file".into(),
            parameters: json!({"type": "object"}),
        }],
        messages: vec![
            Message::User(UserContent::Text("read a".into())),
            Message::Assistant(AssistantContent {
                parts: vec![ContentPart::ToolCall(call.clone())],
                stop_reason: StopReason::ToolUse,
                api: "anthropic-messages".into(),
                provider: "anthropic".into(),
                model: "m".into(),
            }),
            Message::ToolResult(ToolResult {
                tool_call_id: call.id.clone(),
                tool_name: call.name.clone(),
                parts: vec![ContentPart::Text(TextPart { text: "ok".into() })],
                is_error: false,
                ..ToolResult::default()
            }),
        ],
    };
    let cloned = context.clone();
    assert_eq!(cloned, context);
    let Message::ToolResult(result) = &cloned.messages[2] else {
        panic!("third message is not a tool result");
    };
    assert_eq!(result.tool_call_id, "call_1");
}
