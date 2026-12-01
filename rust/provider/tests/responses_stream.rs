use oxap_provider::{
    AssistantBlock, AssistantMessage, Cost, Event, Model, ResponsesStream, ServiceTier, StopReason,
    TextPart, ThinkingPart, ToolCall,
};

fn model() -> Model {
    Model {
        id: "gpt-5".into(),
        api: "openai-responses".into(),
        provider: "openai".into(),
        cost: Cost {
            input: 1.0,
            output: 3.0,
            ..Cost::default()
        },
        ..Model::default()
    }
}

fn run(events: &[&str], tier: Option<ServiceTier>) -> Vec<Event> {
    let mut stream = ResponsesStream::new(model(), tier, || 7);
    let mut out = vec![stream.start()];
    for data in events {
        stream.push(data, &mut out);
    }
    stream.finish(&mut out);
    out
}

fn kinds(events: &[Event]) -> Vec<&'static str> {
    events.iter().map(|event| event.kind().as_str()).collect()
}

fn done(events: &[Event]) -> &AssistantMessage {
    match events.last() {
        Some(Event::Done { message }) => message,
        other => panic!("the stream ended with {other:?}, want done"),
    }
}

fn text(text: &str) -> AssistantBlock {
    AssistantBlock::Text(TextPart { text: text.into() })
}

#[test]
fn text_then_a_function_call_end_in_done_with_a_compound_id_usage_and_tool_use() {
    let events = run(
        &[
            r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"msg_1"}}"#,
            r#"{"type":"response.output_text.delta","output_index":0,"delta":"rea"}"#,
            r#"{"type":"response.output_text.delta","output_index":0,"delta":"dy"}"#,
            r#"{"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"record_quirk","arguments":""}}"#,
            r#"{"type":"response.function_call_arguments.delta","output_index":1,"item_id":"fc_1","delta":"{\"note\":"}"#,
            r#"{"type":"response.function_call_arguments.delta","output_index":1,"item_id":"fc_1","delta":"\"smoke\"}"}"#,
            r#"{"type":"response.output_item.done","output_index":1,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"record_quirk","arguments":"{\"note\":\"smoke\"}"}}"#,
            r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":2000000,"output_tokens":1000000}}}"#,
        ],
        None,
    );
    assert_eq!(
        kinds(&events),
        [
            "start",
            "text_start",
            "text_delta",
            "text_delta",
            "text_end",
            "toolcall_start",
            "toolcall_delta",
            "toolcall_delta",
            "toolcall_end",
            "done"
        ]
    );
    let call = ToolCall {
        id: "call_1|fc_1".into(),
        name: "record_quirk".into(),
        arguments: r#"{"note":"smoke"}"#.into(),
        thought_signature: None,
    };
    assert!(matches!(
        &events[4],
        Event::TextEnd { content_index: 0, text, .. } if text == "ready"
    ));
    assert!(matches!(
        &events[5],
        Event::ToolCallStart { content_index: 1, id, name, .. } if id == "call_1|fc_1" && name == "record_quirk"
    ));
    assert!(matches!(
        &events[8],
        Event::ToolCallEnd { content_index: 1, tool_call, .. } if *tool_call == call
    ));
    let message = done(&events);
    assert_eq!(
        message.content,
        [text("ready"), AssistantBlock::ToolCall(call)]
    );
    assert_eq!(message.stop_reason, StopReason::ToolUse);
    assert_eq!(
        (
            message.usage.input_tokens,
            message.usage.output_tokens,
            message.usage.total_tokens
        ),
        (2_000_000, 1_000_000, 3_000_000)
    );
    assert_eq!(
        (
            message.usage.cost.input,
            message.usage.cost.output,
            message.usage.cost.total
        ),
        (2.0, 3.0, 5.0)
    );
    assert_eq!(
        (
            message.api.as_str(),
            message.provider.as_str(),
            message.model.as_str(),
            message.timestamp
        ),
        ("openai-responses", "openai", "gpt-5", 7)
    );
}

#[test]
fn reasoning_closes_when_text_begins_and_an_incomplete_response_stops_for_length() {
    let events = run(
        &[
            r#"{"type":"response.reasoning.delta","output_index":0,"delta":"think"}"#,
            r#"{"type":"response.output_text.delta","output_index":1,"delta":"cut"}"#,
            r#"{"type":"response.completed","response":{"status":"incomplete"}}"#,
        ],
        None,
    );
    assert_eq!(
        kinds(&events),
        [
            "start",
            "thinking_start",
            "thinking_delta",
            "thinking_end",
            "text_start",
            "text_delta",
            "text_end",
            "done"
        ]
    );
    let message = done(&events);
    assert_eq!(
        message.content,
        [
            AssistantBlock::Thinking(ThinkingPart {
                thinking: "think".into(),
                signature: String::new(),
            }),
            text("cut")
        ]
    );
    assert_eq!(message.stop_reason, StopReason::Length);
}

#[test]
fn each_message_item_is_its_own_text_block() {
    let events = run(
        &[
            r#"{"type":"response.output_text.delta","output_index":0,"delta":"one"}"#,
            r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"message","id":"msg_1"}}"#,
            r#"{"type":"response.output_text.delta","output_index":1,"delta":"two"}"#,
        ],
        None,
    );
    assert_eq!(done(&events).content, [text("one"), text("two")]);
    assert_eq!(done(&events).stop_reason, StopReason::Stop);
}

#[test]
fn the_flex_tier_halves_and_the_priority_tier_doubles_the_cost() {
    let completed = [
        r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":1000000,"output_tokens":1000000}}}"#,
    ];
    let total = |tier| done(&run(&completed, tier)).usage.cost.total;
    assert_eq!(
        (
            total(None),
            total(Some(ServiceTier::Default)),
            total(Some(ServiceTier::Flex)),
            total(Some(ServiceTier::Priority))
        ),
        (4.0, 4.0, 2.0, 8.0)
    );
}

#[test]
fn an_empty_stream_is_done_with_one_empty_text_block() {
    let events = run(&[], None);
    assert_eq!(kinds(&events), ["start", "done"]);
    assert_eq!(done(&events).content, [text("")]);
}

#[test]
fn arguments_for_an_unknown_item_and_a_repeated_done_add_nothing() {
    let added = r#"{"type":"response.output_item.added","item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"ls"}}"#;
    let done_call =
        r#"{"type":"response.output_item.done","item":{"type":"function_call","id":"fc_1"}}"#;
    let events = run(
        &[
            r#"{"type":"response.function_call_arguments.delta","item_id":"fc_9","delta":"{}"}"#,
            "not json",
            added,
            done_call,
            done_call,
        ],
        None,
    );
    assert_eq!(
        kinds(&events),
        ["start", "toolcall_start", "toolcall_end", "done"]
    );
    let call = ToolCall {
        id: "call_1|fc_1".into(),
        name: "ls".into(),
        ..ToolCall::default()
    };
    assert_eq!(done(&events).content, [AssistantBlock::ToolCall(call)]);
}
