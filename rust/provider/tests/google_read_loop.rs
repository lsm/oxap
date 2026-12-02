use std::collections::VecDeque;
use std::io::{self, Read};

use oxap_provider::{
    stream_google, AssistantBlock, AssistantMessage, Cost, Event, Model, StopReason, StreamOptions,
    TextPart, ThinkingPart, ToolCall, CANCELLED_REASON, READ_FAILED_REASON,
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

fn run_status(
    status: u16,
    chunks: Vec<io::Result<Vec<u8>>>,
    cancelled: impl Fn() -> bool,
) -> Vec<Event> {
    let mut events = Vec::new();
    stream_google(
        model(),
        &StreamOptions::default(),
        || 7,
        status,
        Body(chunks.into()),
        cancelled,
        |event| events.push(event),
    );
    events
}

fn run(chunks: &[&[u8]]) -> Vec<Event> {
    run_status(
        200,
        chunks.iter().map(|chunk| Ok(chunk.to_vec())).collect(),
        || false,
    )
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

#[test]
fn frames_split_across_reads_and_inside_a_character_end_in_done_with_usage_and_cost() {
    let whole = concat!(
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"hm\",\"thought\":true,\"thoughtSignature\":\"c2ln\"}]}}]}\n\n",
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Hé\"}]}}]}\r\n\r\n",
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"llo\"},{\"functionCall\":{\"name\":\"bash\",\"args\":{\"cmd\":\"ls\"}}}]},\"finishReason\":\"STOP\"}],",
        "\"usageMetadata\":{\"promptTokenCount\":2000000,\"candidatesTokenCount\":1000000}}\n\n",
    )
    .as_bytes();
    let split = whole.iter().position(|&byte| byte == 0xc3).unwrap() + 1;
    let events = run(&[&whole[..split], &whole[split..]]);
    assert_eq!(
        kinds(&events),
        [
            "start",
            "thinking_start",
            "thinking_delta",
            "thinking_end",
            "text_start",
            "text_delta",
            "text_delta",
            "text_end",
            "toolcall_start",
            "toolcall_delta",
            "toolcall_end",
            "done"
        ]
    );
    let message = done(&events);
    assert_eq!(
        message.content,
        [
            AssistantBlock::Thinking(ThinkingPart {
                thinking: "hm".into(),
                signature: "c2ln".into(),
            }),
            AssistantBlock::Text(TextPart {
                text: "Héllo".into()
            }),
            AssistantBlock::ToolCall(ToolCall {
                id: "bash_7_1".into(),
                name: "bash".into(),
                arguments: r#"{"cmd":"ls"}"#.into(),
                thought_signature: None,
            }),
        ]
    );
    assert_eq!(message.stop_reason, StopReason::Stop);
    assert_eq!(
        (
            message.usage.input_tokens,
            message.usage.output_tokens,
            message.usage.total_tokens,
            message.usage.cost.total
        ),
        (2_000_000, 1_000_000, 3_000_000, 5.0)
    );
}

#[test]
fn an_empty_body_is_done_with_one_empty_text_block() {
    let events = run(&[]);
    assert_eq!(kinds(&events), ["start", "done"]);
    assert_eq!(
        done(&events).content,
        [AssistantBlock::Text(TextPart::default())]
    );
}

#[test]
fn a_failed_read_or_a_cancel_ends_the_stream_with_an_error_and_no_done() {
    let failed = run_status(
        200,
        vec![
            Ok(b"data: {\"candidates\":[]}\n\n".to_vec()),
            Err(io::Error::other("reset")),
        ],
        || false,
    );
    assert_eq!(kinds(&failed), ["start", "error"]);
    assert!(matches!(failed.last(), Some(Event::Error { reason }) if reason == READ_FAILED_REASON));

    let cancelled = run_status(200, vec![Ok(b"data: {}\n\n".to_vec())], || true);
    assert_eq!(kinds(&cancelled), ["start", "error"]);
    assert!(
        matches!(cancelled.last(), Some(Event::Error { reason }) if reason == CANCELLED_REASON)
    );
}

fn reason(events: &[Event]) -> &str {
    assert_eq!(kinds(events), ["error"]);
    match &events[0] {
        Event::Error { reason } => reason,
        other => panic!("expected an error, got {other:?}"),
    }
}

#[test]
fn a_refused_request_is_one_error_naming_the_status_and_the_api_status_and_message() {
    let events = run_status(
        401,
        vec![
            Ok(br#"{"error":{"code":401,"message":"API key not valid."#.to_vec()),
            Ok(br#"","status":"UNAUTHENTICATED"}}"#.to_vec()),
        ],
        || false,
    );
    assert_eq!(
        reason(&events),
        "google request failed: HTTP 401 (UNAUTHENTICATED: API key not valid.)"
    );
    let bare = run_status(
        400,
        vec![Ok(
            br#"{"error":{"code":400,"message":"bad","status":""}}"#.to_vec()
        )],
        || false,
    );
    assert_eq!(reason(&bare), "google request failed: HTTP 400 (bad)");
}

#[test]
fn a_refused_request_without_a_usable_api_message_names_only_the_status() {
    let bodies: [Vec<io::Result<Vec<u8>>>; 5] = [
        vec![Ok(b"<html>oops</html>".to_vec())],
        vec![Ok(br#"{"error":"plain"}"#.to_vec())],
        vec![Ok(br#"{"error":{"message":""}}"#.to_vec())],
        vec![
            Ok(br#"{"error":{"message":"cut"}}"#.to_vec()),
            Err(io::Error::other("reset")),
        ],
        vec![Ok(format!(
            r#"{{"error":{{"message":"padded"}}}}{}"#,
            " ".repeat(9000)
        )
        .into_bytes())],
    ];
    for body in bodies {
        assert_eq!(
            reason(&run_status(500, body, || false)),
            "google request failed: HTTP 500"
        );
    }
}
