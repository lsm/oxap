use oxap_provider::{
    AssistantBlock, AssistantMessage, Event, EventKind, StopReason, TextPart, ToolCall, Usage,
};

fn message() -> AssistantMessage {
    AssistantMessage {
        content: vec![AssistantBlock::Text(TextPart { text: "hi".into() })],
        api: "anthropic-messages".into(),
        provider: "anthropic".into(),
        model: "m".into(),
        usage: Usage::default(),
        stop_reason: StopReason::Stop,
        timestamp: 7,
    }
}

#[test]
fn every_event_reports_the_go_event_kind_spelling() {
    let partial = message();
    let call = ToolCall {
        id: "call_1".into(),
        name: "read".into(),
        arguments: "{}".into(),
        thought_signature: None,
    };
    let events = [
        Event::Start {
            partial: partial.clone(),
        },
        Event::TextStart {
            content_index: 0,
            partial: partial.clone(),
        },
        Event::TextDelta {
            content_index: 0,
            delta: "h".into(),
            partial: partial.clone(),
        },
        Event::TextEnd {
            content_index: 0,
            text: "hi".into(),
            partial: partial.clone(),
        },
        Event::ThinkingStart {
            content_index: 1,
            partial: partial.clone(),
        },
        Event::ThinkingDelta {
            content_index: 1,
            delta: "t".into(),
            partial: partial.clone(),
        },
        Event::ThinkingEnd {
            content_index: 1,
            thinking: "t".into(),
            partial: partial.clone(),
        },
        Event::ToolCallStart {
            content_index: 2,
            id: call.id.clone(),
            name: call.name.clone(),
            partial: partial.clone(),
        },
        Event::ToolCallDelta {
            content_index: 2,
            delta: "{}".into(),
            partial: partial.clone(),
        },
        Event::ToolCallEnd {
            content_index: 2,
            tool_call: call,
            partial: partial.clone(),
        },
        Event::Done { message: partial },
        Event::Error {
            reason: "boom".into(),
        },
        Event::Keepalive,
    ];
    let kinds: Vec<&str> = events.iter().map(|event| event.kind().as_str()).collect();
    assert_eq!(
        kinds,
        [
            "start",
            "text_start",
            "text_delta",
            "text_end",
            "thinking_start",
            "thinking_delta",
            "thinking_end",
            "toolcall_start",
            "toolcall_delta",
            "toolcall_end",
            "done",
            "error",
            "keepalive"
        ]
    );
    assert_eq!(events[10].kind(), EventKind::Done);
}
