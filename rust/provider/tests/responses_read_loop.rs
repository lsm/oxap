use std::collections::VecDeque;
use std::io::{self, Read};

use oxap_provider::{
    stream_responses, AssistantBlock, AssistantMessage, Cost, Event, Model, ServiceTier,
    StopReason, StreamOptions, TextPart, ThinkingPart, ToolCall, CANCELLED_REASON,
    READ_FAILED_REASON,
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

struct Body(VecDeque<io::Result<Vec<u8>>>);

impl Read for Body {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let Some(chunk) = self.0.pop_front() else {
            return Ok(0);
        };
        let mut chunk = chunk?;
        let read = chunk.len().min(buffer.len());
        buffer[..read].copy_from_slice(&chunk[..read]);
        if read < chunk.len() {
            self.0.push_front(Ok(chunk.split_off(read)));
        }
        Ok(read)
    }
}

fn run_with(
    chunks: Vec<io::Result<Vec<u8>>>,
    tier: Option<ServiceTier>,
    cancelled: impl Fn() -> bool,
) -> Vec<Event> {
    run_status(200, chunks, tier, cancelled)
}

fn run_status(
    status: u16,
    chunks: Vec<io::Result<Vec<u8>>>,
    tier: Option<ServiceTier>,
    cancelled: impl Fn() -> bool,
) -> Vec<Event> {
    let mut events = Vec::new();
    stream_responses(
        model(),
        &StreamOptions::default(),
        tier,
        || 7,
        status,
        Body(chunks.into()),
        cancelled,
        |event| events.push(event),
    );
    events
}

fn sse(events: &[&str]) -> Vec<u8> {
    events
        .iter()
        .map(|data| format!("data: {data}\n\n"))
        .collect::<String>()
        .into_bytes()
}

fn run(events: &[&str], tier: Option<ServiceTier>) -> Vec<Event> {
    run_with(vec![Ok(sse(events))], tier, || false)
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
fn a_read_failure_and_a_cancellation_end_in_their_errors() {
    let failed = run_with(
        vec![
            Ok(sse(&[
                r#"{"type":"response.output_text.delta","delta":"hi"}"#,
            ])),
            Err(io::Error::other("reset")),
        ],
        None,
        || false,
    );
    assert!(matches!(
        failed.last(),
        Some(Event::Error { reason }) if reason == READ_FAILED_REASON
    ));
    let cancelled = run_with(vec![Ok(sse(&[]))], None, || true);
    assert_eq!(kinds(&cancelled), ["start", "error"]);
    assert!(matches!(
        cancelled.last(),
        Some(Event::Error { reason }) if reason == CANCELLED_REASON
    ));
}

fn refused(status: u16, body: &str) -> String {
    let events = run_status(status, vec![Ok(body.as_bytes().to_vec())], None, || false);
    match events.as_slice() {
        [Event::Error { reason }] => reason.clone(),
        other => panic!("a refused request emitted {other:?}, want one error"),
    }
}

#[test]
fn a_refused_request_is_one_error_naming_the_provider_status_and_api_error() {
    assert_eq!(
        refused(
            429,
            r#"{"error":{"type":"usage_limit_reached","message":"The usage limit has been reached","resets_at":1789805636}}"#
        ),
        "openai request failed: HTTP 429 (usage_limit_reached: The usage limit has been reached)"
    );
    assert_eq!(
        refused(401, r#"{"error":{"message":"Invalid Authentication"}}"#),
        "openai request failed: HTTP 401 (Invalid Authentication)"
    );
    assert_eq!(
        refused(400, r#"{"error":{"type":"invalid_request_error"}}"#),
        "openai request failed: HTTP 400 (invalid_request_error)"
    );
    assert_eq!(
        refused(502, r#"{"error":"upstream exploded"}"#),
        "openai request failed: HTTP 502 (upstream exploded)"
    );
    assert_eq!(
        refused(
            400,
            r#"{"detail":"The model is not supported.","message":"ignored"}"#
        ),
        "openai request failed: HTTP 400 (The model is not supported.)"
    );
    assert_eq!(
        refused(503, r#"{"message":"overloaded"}"#),
        "openai request failed: HTTP 503 (overloaded)"
    );
}

#[test]
fn a_refused_output_limit_names_where_to_set_the_models_limit() {
    assert_eq!(
        refused(
            400,
            r#"{"error":{"type":"invalid_request_error","message":"max_output_tokens must be at most 4096"}}"#
        ),
        "openai request failed: HTTP 400 (invalid_request_error: max_output_tokens must be at most 4096); set this model's max_tokens in providers.json"
    );
    assert_eq!(
        refused(400, r#"{"detail":"'max_completion_tokens' is too large"}"#),
        "openai request failed: HTTP 400 ('max_completion_tokens' is too large); set this model's max_tokens in providers.json"
    );
}

#[test]
fn a_refusal_body_it_cannot_read_adds_no_detail() {
    for body in [
        "not json".to_owned(),
        "[1,2,3]".to_owned(),
        "{}".to_owned(),
        r#"{"error":{"message":""}}"#.to_owned(),
        r#"{"error":123,"detail":"ignored"}"#.to_owned(),
        format!(r#"{{"error":"{}"}}"#, "x".repeat(8192)),
    ] {
        assert_eq!(refused(500, &body), "openai request failed: HTTP 500");
    }
    let failed = run_status(500, vec![Err(io::Error::other("reset"))], None, || false);
    assert_eq!(
        failed,
        vec![Event::Error {
            reason: "openai request failed: HTTP 500".into()
        }]
    );
}
