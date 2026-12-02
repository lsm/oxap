use oxap_provider::{
    AssistantBlock, AssistantMessage, Cost, Event, GoogleStream, Model, StopReason, TextPart,
    ThinkingPart, ToolCall,
};

fn model() -> Model {
    Model {
        id: "gemini-2.5-pro".into(),
        api: "google-generative-ai".into(),
        provider: "google".into(),
        cost: Cost {
            input: 1.0,
            output: 3.0,
            ..Cost::default()
        },
        ..Model::default()
    }
}

fn frame(parts: &str, tail: &str) -> String {
    format!(r#"{{"candidates":[{{"content":{{"parts":[{parts}]}}{tail}}}]}}"#)
}

fn run(frames: &[String]) -> Vec<Event> {
    let mut stream = GoogleStream::new(model(), || 7);
    let mut out = vec![stream.start()];
    for data in frames {
        stream.push(data, &mut out);
    }
    stream.finish(&mut out);
    out
}

fn kinds(events: &[Event]) -> Vec<(&'static str, Option<usize>)> {
    events
        .iter()
        .map(|event| {
            let index = match event {
                Event::TextStart { content_index, .. }
                | Event::TextDelta { content_index, .. }
                | Event::TextEnd { content_index, .. }
                | Event::ThinkingStart { content_index, .. }
                | Event::ThinkingDelta { content_index, .. }
                | Event::ThinkingEnd { content_index, .. }
                | Event::ToolCallStart { content_index, .. }
                | Event::ToolCallDelta { content_index, .. }
                | Event::ToolCallEnd { content_index, .. } => Some(*content_index),
                _ => None,
            };
            (event.kind().as_str(), index)
        })
        .collect()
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

fn call(id: &str, name: &str, arguments: &str, signature: Option<&str>) -> AssistantBlock {
    AssistantBlock::ToolCall(ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: arguments.into(),
        thought_signature: signature.map(Into::into),
    })
}

#[test]
fn thinking_text_and_a_call_become_blocks_in_order_with_their_signatures() {
    let events = run(&[
        frame(
            r#"{"text":"Let me ","thought":true,"thoughtSignature":"c2ln"},{"text":"see","thought":true,"thoughtSignature":"MQ=="}"#,
            "",
        ),
        frame(r#"{"text":"Hel"},{"text":"lo"}"#, ""),
        frame(
            r#"{"functionCall":{"name":"bash","args":{"cmd":"ls"}},"thoughtSignature":"Y2FsbA=="},{"text":"Done."}"#,
            r#","finishReason":"STOP""#,
        ),
    ]);
    assert_eq!(
        kinds(&events),
        [
            ("start", None),
            ("thinking_start", Some(0)),
            ("thinking_delta", Some(0)),
            ("thinking_delta", Some(0)),
            ("thinking_end", Some(0)),
            ("text_start", Some(1)),
            ("text_delta", Some(1)),
            ("text_delta", Some(1)),
            ("text_end", Some(1)),
            ("toolcall_start", Some(2)),
            ("toolcall_delta", Some(2)),
            ("toolcall_end", Some(2)),
            ("text_start", Some(3)),
            ("text_delta", Some(3)),
            ("text_end", Some(3)),
            ("done", None)
        ]
    );
    let message = done(&events);
    assert_eq!(
        message.content,
        [
            AssistantBlock::Thinking(ThinkingPart {
                thinking: "Let me see".into(),
                signature: "c2lnMQ==".into(),
            }),
            text("Hello"),
            call("bash_7_1", "bash", r#"{"cmd":"ls"}"#, Some("Y2FsbA==")),
            text("Done."),
        ]
    );
    assert_eq!(message.stop_reason, StopReason::Stop);
    assert!(events.iter().any(|event| matches!(
        event,
        Event::ThinkingEnd { thinking, .. } if thinking == "Let me see"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        Event::ToolCallDelta { delta, .. } if delta == r#"{"cmd":"ls"}"#
    )));
}

#[test]
fn a_call_keeps_its_own_id_and_only_calls_without_one_are_numbered() {
    let events = run(&[frame(
        r#"{"functionCall":{"id":"call_a","name":"a","args":{}}},{"functionCall":{"name":"b"}},{"functionCall":{"name":"c","args":{}}}"#,
        "",
    )]);
    assert_eq!(
        done(&events).content,
        [
            call("call_a", "a", "{}", None),
            call("b_7_1", "b", "", None),
            call("c_7_2", "c", "{}", None),
        ]
    );
    assert!(events.iter().any(|event| matches!(
        event,
        Event::ToolCallStart { id, name, .. } if id == "b_7_1" && name == "b"
    )));
}

#[test]
fn usage_keeps_the_last_nonzero_counts_and_totals_them_when_the_provider_does_not() {
    let events = run(&[
        format!(
            r#"{{"usageMetadata":{{"promptTokenCount":2000000,"candidatesTokenCount":1,"totalTokenCount":0}},{}"#,
            &frame(r#"{"text":"a"}"#, r#","finishReason":"MAX_TOKENS""#)[1..]
        ),
        r#"{"usageMetadata":{"candidatesTokenCount":900000,"thoughtsTokenCount":100000}}"#.into(),
        r#"{"usageMetadata":{"promptTokenCount":0,"candidatesTokenCount":0}}"#.into(),
    ]);
    let message = done(&events);
    assert_eq!(
        (
            message.usage.input_tokens,
            message.usage.output_tokens,
            message.usage.total_tokens
        ),
        (2000000, 1000000, 3000000)
    );
    assert_eq!(message.usage.cost.total, 5.0);
    assert_eq!(message.stop_reason, StopReason::Length);
}

#[test]
fn the_provider_total_wins_and_another_finish_reason_is_an_error() {
    let events = run(&[format!(
        r#"{{"usageMetadata":{{"promptTokenCount":3,"candidatesTokenCount":4,"totalTokenCount":9}},{}"#,
        &frame(r#"{"text":"a"}"#, r#","finishReason":"SAFETY""#)[1..]
    )]);
    let message = done(&events);
    assert_eq!(message.usage.total_tokens, 9);
    assert_eq!(message.stop_reason, StopReason::Error);
}

#[test]
fn a_stream_without_readable_parts_ends_in_done_with_one_empty_text() {
    let events = run(&["not json".into(), "{}".into(), frame(r#"{"text":""}"#, "")]);
    assert_eq!(kinds(&events), [("start", None), ("done", None)]);
    let message = done(&events);
    assert_eq!(message.content, [text("")]);
    assert_eq!(message.stop_reason, StopReason::Stop);
    assert_eq!(
        (
            message.api.as_str(),
            message.provider.as_str(),
            message.model.as_str(),
            message.timestamp
        ),
        ("google-generative-ai", "google", "gemini-2.5-pro", 7)
    );
}
