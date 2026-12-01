use std::collections::VecDeque;
use std::io::{self, Read};

use oxap_provider::{
    stream_ollama, AssistantBlock, AssistantMessage, Cost, Event, Model, StopReason, StreamOptions,
    TextPart, ToolCall, CANCELLED_REASON, OLLAMA_READ_ERROR_REASON,
};

fn model() -> Model {
    Model {
        id: "llama3.2".into(),
        api: "ollama".into(),
        provider: "ollama".into(),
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

fn run_with(chunks: Vec<io::Result<Vec<u8>>>, cancelled: impl Fn() -> bool) -> Vec<Event> {
    run_status(200, chunks, cancelled)
}

fn run_status(
    status: u16,
    chunks: Vec<io::Result<Vec<u8>>>,
    cancelled: impl Fn() -> bool,
) -> Vec<Event> {
    let mut events = Vec::new();
    stream_ollama(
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
    run_with(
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

fn text(text: &str) -> AssistantBlock {
    AssistantBlock::Text(TextPart { text: text.into() })
}

#[test]
fn text_lines_split_across_reads_and_inside_a_character_end_in_done_with_usage_and_cost() {
    let whole = concat!(
        r#"{"message":{"role":"assistant","content":"Hé"},"done":false}"#,
        "\n",
        r#"{"message":{"role":"assistant","content":"llo"},"done":false}"#,
        "\n",
        r#"{"message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":2000000,"eval_count":1000000}"#,
        "\n",
    )
    .as_bytes();
    let split = whole.iter().position(|&byte| byte == 0xc3).unwrap() + 1;
    let events = run(&[&whole[..split], &whole[split..]]);
    assert_eq!(
        kinds(&events),
        [
            "start",
            "text_start",
            "text_delta",
            "text_delta",
            "text_end",
            "done"
        ]
    );
    let deltas: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            Event::TextDelta { delta, .. } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(deltas, ["Hé", "llo"]);
    let message = done(&events);
    assert_eq!(message.content, [text("Héllo")]);
    assert_eq!(message.stop_reason, StopReason::Stop);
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
        ("ollama", "ollama", "llama3.2", 7)
    );
}

#[test]
fn a_tool_call_closes_the_open_text_takes_a_generated_id_and_stops_for_tool_use() {
    let events = run(&[concat!(
        r#"{"message":{"role":"assistant","content":"Let me look."}}"#,
        "\n",
        r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"bash","arguments":{"cmd":"ls"}}},{"function":{"name":"read","arguments":{"path":"a"}}}]},"done":true,"done_reason":"stop"}"#,
        "\n",
    )
    .as_bytes()]);
    assert_eq!(
        kinds(&events),
        [
            "start",
            "text_start",
            "text_delta",
            "text_end",
            "toolcall_start",
            "toolcall_delta",
            "toolcall_end",
            "toolcall_start",
            "toolcall_delta",
            "toolcall_end",
            "done"
        ]
    );
    let call = |id: &str, name: &str, arguments: &str| ToolCall {
        id: id.into(),
        name: name.into(),
        arguments: arguments.into(),
        thought_signature: None,
    };
    let bash = call("bash_7_1", "bash", r#"{"cmd":"ls"}"#);
    let read = call("read_7_2", "read", r#"{"path":"a"}"#);
    assert!(matches!(
        &events[4],
        Event::ToolCallStart { content_index: 1, id, name, .. } if id == "bash_7_1" && name == "bash"
    ));
    assert!(matches!(
        &events[5],
        Event::ToolCallDelta { content_index: 1, delta, .. } if delta == r#"{"cmd":"ls"}"#
    ));
    assert!(matches!(
        &events[9],
        Event::ToolCallEnd { content_index: 2, tool_call, .. } if *tool_call == read
    ));
    let message = done(&events);
    assert_eq!(
        message.content,
        [
            text("Let me look."),
            AssistantBlock::ToolCall(bash),
            AssistantBlock::ToolCall(read)
        ]
    );
    assert_eq!(message.stop_reason, StopReason::ToolUse);
}

#[test]
fn an_unterminated_last_line_is_still_read_and_a_malformed_line_is_skipped() {
    let events = run(&[concat!(
        r#"{"message":{"content":"cut"}}"#,
        "\n{\"message\":\n",
        r#"{"message":{"content":" off"},"done":true,"done_reason":"length","eval_count":4}"#,
    )
    .as_bytes()]);
    let message = done(&events);
    assert_eq!(message.content, [text("cut off")]);
    assert_eq!(message.stop_reason, StopReason::Length);
    assert_eq!(message.usage.output_tokens, 4);
}

#[test]
fn an_empty_body_is_done_with_one_empty_text_block() {
    let events = run(&[]);
    assert_eq!(kinds(&events), ["start", "done"]);
    assert_eq!(done(&events).content, [text("")]);
}

#[test]
fn a_failed_read_or_a_cancel_ends_the_stream_with_an_error_and_no_done() {
    let failed = run_with(
        vec![
            Ok(br#"{"message":{"content":"partial"}}"#.to_vec()),
            Err(io::Error::other("reset")),
        ],
        || false,
    );
    assert_eq!(kinds(&failed), ["start", "error"]);
    assert!(
        matches!(failed.last(), Some(Event::Error { reason }) if reason == OLLAMA_READ_ERROR_REASON)
    );

    let cancelled = run_with(vec![Ok(b"{}\n".to_vec())], || true);
    assert_eq!(kinds(&cancelled), ["start", "error"]);
    assert!(
        matches!(cancelled.last(), Some(Event::Error { reason }) if reason == CANCELLED_REASON)
    );
}

fn failure(status: u16, chunks: Vec<io::Result<Vec<u8>>>) -> Vec<Event> {
    run_status(status, chunks, || false)
}

fn reason(events: &[Event]) -> &str {
    assert_eq!(kinds(events), ["error"]);
    match &events[0] {
        Event::Error { reason } => reason,
        other => panic!("expected an error, got {other:?}"),
    }
}

#[test]
fn a_refused_request_is_one_error_naming_the_status_and_the_api_message() {
    let events = failure(
        404,
        vec![
            Ok(br#"{"error":"model 'llama3' not found, "#.to_vec()),
            Ok(br#"try pulling it first"}"#.to_vec()),
        ],
    );
    assert_eq!(
        reason(&events),
        "ollama request failed: HTTP 404 (model 'llama3' not found, try pulling it first)"
    );
}

#[test]
fn a_refused_request_without_a_usable_api_message_names_only_the_status() {
    let bodies: [Vec<io::Result<Vec<u8>>>; 5] = [
        vec![Ok(b"<html>oops</html>".to_vec())],
        vec![Ok(br#"{"error":""}"#.to_vec())],
        vec![Ok(br#"{"error":{"message":"nested"}}"#.to_vec())],
        vec![
            Ok(br#"{"error":"cut"}"#.to_vec()),
            Err(io::Error::other("reset")),
        ],
        vec![Ok(
            format!(r#"{{"error":"padded"}}{}"#, " ".repeat(9000)).into_bytes()
        )],
    ];
    for body in bodies {
        assert_eq!(
            reason(&failure(500, body)),
            "ollama request failed: HTTP 500"
        );
    }
}
