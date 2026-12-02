use std::collections::VecDeque;
use std::io::{self, Read};

use oxap_provider::{
    stream_azure, AssistantBlock, AssistantMessage, Event, Model, StopReason, StreamOptions,
    TextPart, ToolCall, CANCELLED_REASON, READ_FAILED_REASON,
};

fn model(provider: &str) -> Model {
    Model {
        id: "gpt-4.1".into(),
        api: "azure-openai-responses".into(),
        provider: provider.into(),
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

fn run_as(
    provider: &str,
    status: u16,
    chunks: Vec<io::Result<Vec<u8>>>,
    cancelled: impl Fn() -> bool,
) -> Vec<Event> {
    let mut events = Vec::new();
    stream_azure(
        model(provider),
        &StreamOptions::default(),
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

fn run(events: &[&str]) -> Vec<Event> {
    run_as("azure", 200, vec![Ok(sse(events))], || false)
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
fn text_deltas_and_the_completed_usage_end_in_done() {
    let events = run(&[
        r#"{"type":"response.output_text.delta","delta":"Hel"}"#,
        r#"{"type":"response.output_text.delta","delta":"lo"}"#,
        r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":12,"output_tokens":3}}}"#,
        "[DONE]",
    ]);
    assert!(matches!(events.first(), Some(Event::Start { .. })));
    let message = done(&events);
    assert_eq!(message.content, [text("Hello")]);
    assert_eq!(message.stop_reason, StopReason::Stop);
    assert_eq!(message.api, "azure-openai-responses");
    assert_eq!(message.provider, "azure");
    assert_eq!(
        (
            message.usage.input_tokens,
            message.usage.output_tokens,
            message.usage.total_tokens
        ),
        (12, 3, 15)
    );
}

#[test]
fn an_incomplete_response_stops_for_length() {
    let events = run(&[
        r#"{"type":"response.output_text.delta","delta":"cut"}"#,
        r#"{"type":"response.completed","response":{"status":"incomplete","usage":{"input_tokens":1,"output_tokens":2}}}"#,
    ]);
    assert_eq!(done(&events).stop_reason, StopReason::Length);
}

#[test]
fn a_function_call_the_request_offered_comes_back_as_a_tool_call() {
    let events = run(&[
        r#"{"type":"response.output_item.added","output_index":0,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"read","arguments":""}}"#,
        r#"{"type":"response.function_call_arguments.delta","output_index":0,"item_id":"fc_1","delta":"{\"path\":\"a\"}"}"#,
        r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"read","arguments":"{\"path\":\"a\"}"}}"#,
        r#"{"type":"response.completed","response":{"status":"completed"}}"#,
    ]);
    let message = done(&events);
    assert_eq!(message.stop_reason, StopReason::ToolUse);
    assert!(matches!(
        message.content.as_slice(),
        [AssistantBlock::ToolCall(ToolCall { name, .. })] if name == "read"
    ));
}

#[test]
fn a_read_failure_and_a_cancellation_end_in_their_errors() {
    let failed = run_as(
        "azure",
        200,
        vec![
            Ok(sse(&[
                r#"{"type":"response.output_text.delta","delta":"hi"}"#,
            ])),
            Err(io::Error::other("reset")),
        ],
        || false,
    );
    assert!(matches!(
        failed.last(),
        Some(Event::Error { reason }) if reason == READ_FAILED_REASON
    ));
    let cancelled = run_as("azure", 200, vec![Ok(sse(&[]))], || true);
    assert!(matches!(
        cancelled.last(),
        Some(Event::Error { reason }) if reason == CANCELLED_REASON
    ));
}

fn refused(provider: &str, status: u16, body: &str) -> String {
    let chunks = vec![Ok(body.as_bytes().to_vec())];
    let events = run_as(provider, status, chunks, || false);
    match events.as_slice() {
        [Event::Error { reason }] => reason.clone(),
        other => panic!("a refused request emitted {other:?}, want one error"),
    }
}

#[test]
fn a_refused_request_is_one_azure_error_whatever_the_provider_is_called() {
    assert_eq!(
        refused(
            "azure",
            401,
            r#"{"error":{"code":"401","message":"Access denied due to invalid subscription key."}}"#
        ),
        "azure request failed: HTTP 401 (Access denied due to invalid subscription key.)"
    );
    assert_eq!(
        refused(
            "my-deployment",
            400,
            r#"{"error":{"type":"invalid_request_error","message":"max_output_tokens is too large"}}"#
        ),
        "azure request failed: HTTP 400 (invalid_request_error: max_output_tokens is too large); set this model's max_tokens in providers.json"
    );
    assert_eq!(
        refused("azure", 500, "upstream exploded"),
        "azure request failed: HTTP 500"
    );
}
