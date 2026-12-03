use oxap_provider::{
    build_ollama_body, replayable_tool_arguments, AssistantContent, ContentPart, Context,
    ImagePart, Message, Model, StopReason, StreamOptions, TextPart, ThinkingPart, Tool, ToolCall,
    ToolResult, UserContent,
};
use serde_json::json;

fn model() -> Model {
    Model {
        id: "llama3.2-vision".into(),
        api: "ollama".into(),
        provider: "ollama".into(),
        max_tokens: 64,
        ..Model::default()
    }
}

fn text(value: &str) -> ContentPart {
    ContentPart::Text(TextPart { text: value.into() })
}

fn image(data: &str) -> ContentPart {
    ContentPart::Image(ImagePart {
        data: data.into(),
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
        api: "ollama".into(),
        provider: "ollama".into(),
        model: "llama3.2-vision".into(),
    })
}

fn result(id: &str, parts: Vec<ContentPart>) -> Message {
    Message::ToolResult(ToolResult {
        tool_call_id: id.into(),
        tool_name: "Read".into(),
        parts,
        is_error: false,
        ..ToolResult::default()
    })
}

#[test]
fn a_conversation_becomes_the_ollama_chat_body() {
    let context = Context {
        system_prompt: Some("be concise".into()),
        messages: vec![
            Message::User(UserContent::Parts(vec![
                text("what is this"),
                image("aGk="),
            ])),
            assistant(
                vec![
                    ContentPart::Thinking(ThinkingPart {
                        thinking: "look".into(),
                        signature: String::new(),
                    }),
                    text("reading"),
                    call("call-1", "{\"path\":\"a.png\"}"),
                ],
                StopReason::ToolUse,
            ),
            result("call-1", vec![text("image a.png"), image("b64")]),
        ],
        tools: vec![Tool {
            name: "Read".into(),
            description: "read".into(),
            parameters: json!({"type": "object"}),
        }],
    };
    let options = StreamOptions {
        temperature: Some(0.2),
        max_tokens: Some(12),
        ..StreamOptions::default()
    };
    assert_eq!(
        build_ollama_body(&model(), &context, &options),
        json!({
            "model": "llama3.2-vision",
            "stream": true,
            "messages": [
                {"role": "system", "content": "be concise"},
                {"role": "user", "content": "what is this", "images": ["aGk="]},
                {
                    "role": "assistant",
                    "content": "look\nreading",
                    "tool_calls": [{
                        "id": "call-1",
                        "type": "function",
                        "function": {"name": "Read", "arguments": "{\"path\":\"a.png\"}"},
                    }],
                },
                {"role": "tool", "content": "image a.png", "images": ["b64"]},
            ],
            "tools": [{
                "type": "function",
                "function": {"name": "Read", "description": "read", "parameters": {"type": "object"}},
            }],
            "options": {"temperature": 0.2, "num_predict": 12},
        })
    );
}

#[test]
fn failed_turns_and_orphaned_results_are_not_sent() {
    let context = Context {
        messages: vec![
            Message::User(UserContent::Text("hello".into())),
            assistant(vec![text("cut")], StopReason::Aborted),
            assistant(vec![text("broke")], StopReason::Error),
            assistant(vec![call("call-1", "{}")], StopReason::ToolUse),
            result("call-1", vec![text("kept")]),
            result("call-9", vec![text("orphan")]),
        ],
        ..Context::default()
    };
    let body = build_ollama_body(&model(), &context, &StreamOptions::default());
    let contents: Vec<&str> = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["content"].as_str().unwrap())
        .collect();
    assert_eq!(contents, ["hello", "", "kept"]);
    assert_eq!(body["options"], json!({"num_predict": 64}));
    assert!(body.get("tools").is_none());
}

#[test]
fn a_tool_call_a_cut_off_reply_left_goes_back_with_empty_arguments() {
    assert_eq!(
        replayable_tool_arguments("{\"path\":\"a\"}"),
        "{\"path\":\"a\"}"
    );
    assert_eq!(replayable_tool_arguments(" {} "), " {} ");
    for cut in ["{\"path\": \"/tmp/x", "", "[1,2]", "{\"a\":1}{"] {
        assert_eq!(replayable_tool_arguments(cut), "{}");
    }
}
