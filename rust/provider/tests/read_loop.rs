use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{self, Read};
use std::rc::Rc;

use oxap_provider::{
    stream_openai, AssistantBlock, Event, Model, StreamOptions, TextPart, CANCELLED_REASON,
    LATE_ARGUMENTS_REASON, READ_ERROR_REASON,
};

fn model() -> Model {
    Model {
        id: "local-model".into(),
        api: "openai-completions".into(),
        provider: "local".into(),
        ..Model::default()
    }
}

fn frame(payload: &str) -> String {
    format!("data: {payload}\n\n")
}

fn text(content: &str) -> String {
    frame(&format!(
        r#"{{"choices":[{{"delta":{{"content":"{content}"}}}}]}}"#
    ))
}

struct Body {
    chunks: VecDeque<io::Result<Vec<u8>>>,
    reads: Rc<Cell<usize>>,
    on_read: Box<dyn Fn()>,
}

impl Body {
    fn new(chunks: Vec<io::Result<String>>) -> Self {
        Body {
            chunks: chunks
                .into_iter()
                .map(|chunk| chunk.map(String::into_bytes))
                .collect(),
            reads: Rc::new(Cell::new(0)),
            on_read: Box::new(|| {}),
        }
    }
}

impl Read for Body {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.reads.set(self.reads.get() + 1);
        (self.on_read)();
        let Some(chunk) = self.chunks.pop_front() else {
            return Ok(0);
        };
        let chunk = chunk?;
        buffer[..chunk.len()].copy_from_slice(&chunk);
        Ok(chunk.len())
    }
}

fn run(options: &StreamOptions, body: Body, cancelled: impl Fn() -> bool) -> Vec<Event> {
    let mut events = Vec::new();
    stream_openai(
        model(),
        options,
        || 42,
        body,
        cancelled,
        |event| events.push(event),
    );
    events
}

fn kinds(events: &[Event]) -> Vec<&'static str> {
    events.iter().map(|event| event.kind().as_str()).collect()
}

fn failure(events: &[Event]) -> &str {
    match events.last() {
        Some(Event::Error { reason }) => reason,
        other => panic!("the stream ended with {other:?}, want an error"),
    }
}

#[test]
fn a_frame_split_across_reads_is_reassembled_and_the_stream_ends_with_the_whole_text() {
    let whole = text("hello") + &text(" world");
    let (head, tail) = whole.split_at(9);
    let events = run(
        &StreamOptions::default(),
        Body::new(vec![Ok(head.into()), Ok(tail.into())]),
        || false,
    );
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
    let Some(Event::Done { message }) = events.last() else {
        unreachable!()
    };
    assert_eq!(
        message.content,
        [AssistantBlock::Text(TextPart {
            text: "hello world".into()
        })]
    );
}

#[test]
fn a_call_cancelled_before_any_byte_reads_nothing_and_ends_with_the_cancel_reason() {
    let body = Body::new(vec![Ok(text("never"))]);
    let reads = body.reads.clone();
    let events = run(&StreamOptions::default(), body, || true);
    assert_eq!(reads.get(), 0);
    assert_eq!(kinds(&events), ["start", "error"]);
    assert_eq!(failure(&events), CANCELLED_REASON);
}

#[test]
fn a_cancel_between_two_frames_of_one_read_stops_before_the_second_and_has_no_done() {
    let checks = Cell::new(0);
    let cancelled = || {
        checks.set(checks.get() + 1);
        checks.get() > 2
    };
    let events = run(
        &StreamOptions::default(),
        Body::new(vec![Ok(text("a") + &text("b"))]),
        cancelled,
    );
    assert_eq!(
        kinds(&events),
        ["start", "text_start", "text_delta", "error"]
    );
    assert_eq!(failure(&events), CANCELLED_REASON);
}

#[test]
fn a_failed_read_ends_the_stream_with_the_read_error_reason() {
    let events = run(
        &StreamOptions::default(),
        Body::new(vec![Ok(text("a")), Err(io::Error::other("reset"))]),
        || false,
    );
    assert_eq!(
        kinds(&events),
        ["start", "text_start", "text_delta", "error"]
    );
    assert_eq!(failure(&events), READ_ERROR_REASON);
}

#[test]
fn an_oversized_line_ends_the_stream_with_the_parser_spelling() {
    let line = "x".repeat(1024 * 1024 + 1);
    let chunks = line
        .as_bytes()
        .chunks(16 * 1024)
        .map(|chunk| Ok(String::from_utf8(chunk.to_vec()).unwrap()))
        .collect();
    let events = run(&StreamOptions::default(), Body::new(chunks), || false);
    assert_eq!(failure(&events), "sse line too large");
}

#[test]
fn late_arguments_end_the_stream_and_nothing_more_is_read() {
    let start = frame(
        r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"f"}}]}}]}"#,
    );
    let late = frame(
        r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{}"}}]}}]}"#,
    );
    let body = Body::new(vec![Ok(start), Ok(text("x")), Ok(late), Ok(text("y"))]);
    let reads = body.reads.clone();
    let events = run(&StreamOptions::default(), body, || false);
    assert_eq!(failure(&events), LATE_ARGUMENTS_REASON);
    assert_eq!(reads.get(), 3);
}

fn reported(payload: &str) -> Vec<Event> {
    let body = Body::new(vec![Ok(text("a") + &frame(payload)), Ok(text("never"))]);
    run(&StreamOptions::default(), body, || false)
}

#[test]
fn an_error_the_provider_reports_mid_stream_ends_it_with_that_message() {
    let events = reported(
        r#"{"error":{"message":"Rate limit exceeded","code":429},"choices":[{"delta":{"content":"lost"}}]}"#,
    );
    assert_eq!(
        kinds(&events),
        ["start", "text_start", "text_delta", "error"]
    );
    assert_eq!(
        failure(&events),
        "provider stream error: Rate limit exceeded"
    );
    assert_eq!(
        failure(&reported(r#"{"error":"upstream timed out"}"#)),
        "provider stream error: upstream timed out"
    );
}

#[test]
fn a_reported_error_without_a_message_is_spelled_as_its_json() {
    assert_eq!(
        failure(&reported(r#"{"error":{"code":500}}"#)),
        r#"provider stream error: {"code":500}"#
    );
    assert_eq!(
        failure(&reported(r#"{"error":{"message":7}}"#)),
        r#"provider stream error: {"message":7}"#
    );
    assert_eq!(
        failure(&reported(r#"{"error":""}"#)),
        r#"provider stream error: """#
    );
}

#[test]
fn a_null_error_and_a_chunk_that_is_not_json_are_skipped() {
    for payload in [
        r#"{"error":null,"choices":[{"delta":{"content":"b"}}]}"#,
        "not json",
    ] {
        let events = reported(payload);
        let Some(Event::Done { message }) = events.last() else {
            panic!("{payload} ended with {:?}, want done", events.last());
        };
        assert!(matches!(
            message.content.as_slice(),
            [AssistantBlock::Text(TextPart { text })] if text.starts_with('a') && text.ends_with("never")
        ));
    }
}

fn ticking(ping_millis: i64) -> Vec<&'static str> {
    let clock = Rc::new(Cell::new(0));
    let mut body = Body::new(vec![Ok(text("a")), Ok(text("b"))]);
    let ticks = clock.clone();
    body.on_read = Box::new(move || ticks.set(ticks.get() + 10));
    let options = StreamOptions {
        ping_millis,
        ..StreamOptions::default()
    };
    let mut events = Vec::new();
    let now = clock.clone();
    stream_openai(
        model(),
        &options,
        move || now.get(),
        body,
        || false,
        |event| events.push(event),
    );
    kinds(&events)
}

#[test]
fn a_keepalive_goes_out_before_a_read_once_the_ping_interval_has_passed_since_the_last() {
    assert_eq!(
        ticking(10),
        [
            "start",
            "text_start",
            "text_delta",
            "keepalive",
            "text_delta",
            "keepalive",
            "text_end",
            "done"
        ]
    );
    let count = |kinds: Vec<&str>| kinds.iter().filter(|kind| **kind == "keepalive").count();
    assert_eq!(count(ticking(15)), 1);
    assert_eq!(count(ticking(0)), 0);
}
