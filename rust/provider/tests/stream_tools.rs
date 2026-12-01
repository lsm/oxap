use oxap_provider::{
    AssistantBlock, AssistantMessage, Event, Model, OpenAiStream, ToolCall, LATE_ARGUMENTS_REASON,
};

fn run(data: &[&str]) -> Vec<Event> {
    let model = Model {
        id: "local-model".into(),
        api: "openai-completions".into(),
        provider: "local".into(),
        ..Model::default()
    };
    let mut stream = OpenAiStream::new(model, || 0);
    let mut events = vec![stream.start()];
    for chunk in data {
        if !stream.push(chunk, &mut events) {
            return events;
        }
    }
    stream.finish(&mut events);
    events
}

fn call(index: i64, id: &str, name: &str, arguments: &str) -> String {
    format!(
        r#"{{"choices":[{{"delta":{{"tool_calls":[{{"index":{index},"id":"{id}","function":{{"name":"{name}","arguments":"{arguments}"}}}}]}}}}]}}"#
    )
}

fn arguments(index: i64, arguments: &str) -> String {
    format!(
        r#"{{"choices":[{{"delta":{{"tool_calls":[{{"index":{index},"function":{{"arguments":"{arguments}"}}}}]}}}}]}}"#
    )
}

fn content(text: &str) -> String {
    format!(r#"{{"choices":[{{"delta":{{"content":"{text}"}}}}]}}"#)
}

fn lifecycle(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| {
            let index = match event {
                Event::TextStart { content_index, .. }
                | Event::TextDelta { content_index, .. }
                | Event::TextEnd { content_index, .. }
                | Event::ThinkingStart { content_index, .. }
                | Event::ThinkingDelta { content_index, .. }
                | Event::ThinkingEnd { content_index, .. }
                | Event::ToolCallStart { content_index, .. }
                | Event::ToolCallDelta { content_index, .. }
                | Event::ToolCallEnd { content_index, .. } => content_index,
                _ => return None,
            };
            Some(format!("{} {index}", event.kind().as_str()))
        })
        .collect()
}

fn ends(events: &[Event]) -> Vec<(&ToolCall, &AssistantMessage)> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::ToolCallEnd {
                tool_call, partial, ..
            } => Some((tool_call, partial)),
            _ => None,
        })
        .collect()
}

fn done(events: &[Event]) -> &AssistantMessage {
    match events.last() {
        Some(Event::Done { message }) => message,
        other => panic!("the stream ended with {other:?}, want done"),
    }
}

fn describe(blocks: &[AssistantBlock]) -> Vec<String> {
    blocks
        .iter()
        .map(|block| match block {
            AssistantBlock::Text(part) => format!("text:{}", part.text),
            AssistantBlock::Thinking(part) => format!("thinking:{}", part.thinking),
            AssistantBlock::ToolCall(call) => format!("call:{}:{}", call.id, call.arguments),
        })
        .collect()
}

#[test]
fn text_reasoning_and_a_tool_call_each_end_before_the_next_starts() {
    let events = run(&[
        &content("hi"),
        r#"{"choices":[{"delta":{"reasoning_content":"plan"}}]}"#,
        &call(0, "call_trace01", "bash", ""),
        &arguments(0, r#"{\"command\":\"ls\"}"#),
    ]);
    assert_eq!(
        lifecycle(&events),
        [
            "text_start 0",
            "text_delta 0",
            "text_end 0",
            "thinking_start 1",
            "thinking_delta 1",
            "thinking_end 1",
            "toolcall_start 2",
            "toolcall_delta 2",
            "toolcall_end 2"
        ]
    );
    assert_eq!(
        describe(&done(&events).content),
        [
            "text:hi",
            "thinking:plan",
            r#"call:call_trace01:{"command":"ls"}"#
        ]
    );
}

#[test]
fn each_call_ends_at_its_start_index_with_only_the_content_before_it() {
    let events = run(&[
        &content("ab"),
        &call(0, "c1", "f", ""),
        &arguments(0, "1"),
        &call(1, "c2", "g", ""),
        &arguments(1, "2"),
    ]);
    assert_eq!(
        lifecycle(&events),
        [
            "text_start 0",
            "text_delta 0",
            "text_end 0",
            "toolcall_start 1",
            "toolcall_delta 1",
            "toolcall_end 1",
            "toolcall_start 2",
            "toolcall_delta 2",
            "toolcall_end 2"
        ]
    );
    let ended = ends(&events);
    assert_eq!(describe(&ended[0].1.content), ["text:ab"]);
    assert_eq!(describe(&ended[1].1.content), ["text:ab", "call:c1:1"]);
}

#[test]
fn the_content_index_follows_arrival_and_the_api_index_keys_the_call() {
    let events = run(&[&call(1, "second", "g", ""), &call(0, "first", "f", "")]);
    let ids: Vec<&str> = ends(&events)
        .iter()
        .map(|(call, _)| call.id.as_str())
        .collect();
    assert_eq!(ids, ["second", "first"]);
    let repeated = run(&[
        &call(7, "c7", "f", r#"{\"p\":"#),
        &call(7, "c7", "f", "1}"),
        &arguments(7, ""),
    ]);
    assert_eq!(
        lifecycle(&repeated),
        [
            "toolcall_start 0",
            "toolcall_delta 0",
            "toolcall_delta 0",
            "toolcall_end 0"
        ]
    );
    assert_eq!(describe(&done(&repeated).content), [r#"call:c7:{"p":1}"#]);
}

#[test]
fn arguments_for_a_call_that_already_ended_fail_the_stream() {
    let events = run(&[
        &call(0, "call_a", "read", r#"{\"p\":"#),
        &call(1, "call_b", "read", "[]"),
        &arguments(0, "1}"),
    ]);
    assert!(
        matches!(events.last(), Some(Event::Error { reason }) if reason == LATE_ARGUMENTS_REASON)
    );
    assert!(!events
        .iter()
        .any(|event| matches!(event, Event::Done { .. })));
}

#[test]
fn a_signature_lands_on_its_open_call_and_a_late_one_is_dropped() {
    let events = run(&[
        &call(0, "call_a", "read", "{}"),
        r#"{"choices":[{"delta":{"content":"done","reasoning_details":[{"type":"reasoning.encrypted","id":"call_a","data":"sig-a"}]}}]}"#,
        r#"{"choices":[{"delta":{"tool_calls":[{"index":1,"id":"call_b","function":{"name":"read","arguments":"[]"}}],"reasoning_details":[{"type":"reasoning.encrypted","id":"call_b","data":"sig-b"}]}}]}"#,
        r#"{"choices":[{"delta":{"content":"x","reasoning_details":[{"type":"reasoning.encrypted","id":"call_a","data":"late"}]}}]}"#,
    ]);
    let ended = ends(&events);
    let signature = |call: &ToolCall| call.thought_signature.clone().unwrap_or_default();
    assert!(signature(ended[0].0).contains("sig-a"));
    assert!(signature(ended[1].0).contains("sig-b"));
    let terminal = &done(&events).content;
    let AssistantBlock::ToolCall(first) = &terminal[0] else {
        panic!("terminal = {terminal:?}");
    };
    let AssistantBlock::ToolCall(second) = &terminal[2] else {
        panic!("terminal = {terminal:?}");
    };
    assert_eq!(
        (signature(first), signature(second)),
        (signature(ended[0].0), signature(ended[1].0))
    );
}
