use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{self, Read};
use std::rc::Rc;

use oxap_provider::{
    stream_anthropic, AssistantBlock, Event, Model, StreamOptions, TextPart, CANCELLED_REASON,
    READ_ERROR_REASON,
};

fn model() -> Model {
    Model {
        id: "claude-test".into(),
        api: "anthropic-messages".into(),
        provider: "anthropic".into(),
        ..Model::default()
    }
}

fn frame(payload: &str) -> String {
    format!("data: {payload}\n\n")
}

fn text_start() -> String {
    frame(r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#)
}

fn text_delta(text: &str) -> String {
    frame(&format!(
        r#"{{"type":"content_block_delta","index":0,"delta":{{"type":"text_delta","text":"{text}"}}}}"#
    ))
}

fn text_stop() -> String {
    frame(r#"{"type":"content_block_stop","index":0}"#)
}

fn unterminated(whole: &str) -> String {
    whole.trim_end().to_owned()
}

struct Body(VecDeque<io::Result<Vec<u8>>>);

impl Read for Body {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let Some(chunk) = self.0.pop_front() else {
            return Ok(0);
        };
        let chunk = chunk?;
        buffer[..chunk.len()].copy_from_slice(&chunk);
        Ok(chunk.len())
    }
}

fn run_with(
    options: &StreamOptions,
    now: impl Fn() -> i64 + Clone + 'static,
    chunks: Vec<io::Result<String>>,
    cancelled: impl Fn() -> bool,
    raw_body: &str,
) -> Vec<Event> {
    let body = Body(
        chunks
            .into_iter()
            .map(|chunk| chunk.map(String::into_bytes))
            .collect(),
    );
    let mut events = Vec::new();
    stream_anthropic(
        model(),
        options,
        now,
        body,
        cancelled,
        || raw_body.to_owned(),
        |event| events.push(event),
    );
    events
}

fn run(chunks: Vec<String>) -> Vec<Event> {
    run_with(
        &StreamOptions::default(),
        || 42,
        chunks.into_iter().map(Ok).collect(),
        || false,
        "",
    )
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

fn done_content(events: &[Event]) -> Vec<AssistantBlock> {
    match events.last() {
        Some(Event::Done { message }) => message.content.clone(),
        other => panic!("the stream ended with {other:?}, want done"),
    }
}

fn text(text: &str) -> Vec<AssistantBlock> {
    vec![AssistantBlock::Text(TextPart { text: text.into() })]
}

#[test]
fn a_text_block_split_across_reads_ends_the_stream_with_a_done_carrying_its_text() {
    let whole = text_start() + &text_delta("hello") + &text_stop();
    let (head, tail) = whole.split_at(30);
    let events = run(vec![head.into(), tail.into()]);
    assert_eq!(
        kinds(&events),
        ["start", "text_start", "text_delta", "text_end", "done"]
    );
    assert_eq!(done_content(&events), text("hello"));
}

#[test]
fn an_api_error_after_progress_ends_the_stream_with_or_without_a_final_delimiter() {
    let error = frame(r#"{"type":"error","error":{"message":"late failure"}}"#);
    let progress = text_start() + &text_delta("partial") + &text_stop();
    for last in [&error, error.trim_end()] {
        let events = run(vec![progress.clone() + last]);
        assert_eq!(
            kinds(&events),
            ["start", "text_start", "text_delta", "text_end", "error"]
        );
        assert!(matches!(&events[2], Event::TextDelta { delta, .. } if delta == "partial"));
        assert_eq!(failure(&events), "late failure");
    }
}

#[test]
fn an_unterminated_last_stop_is_not_applied_and_the_text_still_completes() {
    let events = run(vec![
        text_start(),
        text_delta("tail"),
        unterminated(&text_stop()),
    ]);
    assert_eq!(
        kinds(&events),
        ["start", "text_start", "text_delta", "done"]
    );
    assert_eq!(done_content(&events), text("tail"));
}

#[test]
fn finishing_without_content_fails_with_the_message_of_the_raw_error_body() {
    let events = run_with(
        &StreamOptions::default(),
        || 42,
        vec![Ok(text_start())],
        || false,
        r#"{"type":"error","error":{"message":"overloaded"}}"#,
    );
    assert_eq!(kinds(&events), ["start", "text_start", "error"]);
    assert_eq!(failure(&events), "overloaded");
}

#[test]
fn a_cancel_between_two_buffered_frames_stops_before_the_second_delta() {
    let checks = Cell::new(0);
    let events = run_with(
        &StreamOptions::default(),
        || 42,
        vec![Ok(text_start()
            + &text_delta("a")
            + &text_delta("b")
            + &text_stop())],
        || {
            checks.set(checks.get() + 1);
            checks.get() > 3
        },
        "",
    );
    assert_eq!(
        kinds(&events),
        ["start", "text_start", "text_delta", "error"]
    );
    assert_eq!(failure(&events), CANCELLED_REASON);
}

#[test]
fn a_failed_read_ends_the_stream_before_flushing_an_unterminated_api_error() {
    let tail = r#"data: {"type":"error","error":{"message":"buffered failure"}}"#;
    let events = run_with(
        &StreamOptions::default(),
        || 42,
        vec![
            Ok(text_start() + &text_delta("partial") + tail),
            Err(io::Error::other("reset")),
        ],
        || false,
        "",
    );
    assert_eq!(
        kinds(&events),
        ["start", "text_start", "text_delta", "error"]
    );
    assert_eq!(failure(&events), READ_ERROR_REASON);
}

#[test]
fn a_keepalive_precedes_each_read_once_the_ping_interval_has_elapsed() {
    let clock = Rc::new(Cell::new(0));
    let now = {
        let clock = clock.clone();
        move || {
            clock.set(clock.get() + 60);
            clock.get()
        }
    };
    let options = StreamOptions {
        ping_millis: 50,
        ..StreamOptions::default()
    };
    let events = run_with(
        &options,
        now,
        vec![Ok(text_start() + &text_delta("x") + &text_stop())],
        || false,
        "",
    );
    let keepalives = kinds(&events)
        .into_iter()
        .filter(|kind| *kind == "keepalive")
        .count();
    assert_eq!(keepalives, 2);
    assert_eq!(done_content(&events), text("x"));
}
