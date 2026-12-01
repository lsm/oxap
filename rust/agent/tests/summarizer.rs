use crossbeam_channel::{unbounded, Receiver};
use oxap_agent::{
    auto_compact_at, Cancel, Compaction, Compactor, Config, Event, Run, Streamer, Summarizer,
    TurnRequest, COMPACTED_ACKNOWLEDGEMENT, COMPACTED_HEADER, COMPACTED_REQUEST,
};
use oxap_provider::{
    AssistantBlock, AssistantContent, AssistantMessage, ContentPart, Event as StreamEvent, Message,
    Model, StopReason, StreamOptions, TextPart, ToolCall, Usage, UserContent,
};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Fixture {
    replies: Mutex<Vec<Vec<StreamEvent>>>,
    asked: Mutex<Vec<TurnRequest>>,
}

impl Streamer for Fixture {
    fn stream(&self, request: TurnRequest, _done: Receiver<()>) -> Receiver<StreamEvent> {
        self.asked.lock().unwrap().push(request);
        let mut replies = self.replies.lock().unwrap();
        let reply = if replies.is_empty() {
            Vec::new()
        } else {
            replies.remove(0)
        };
        let (out, events) = unbounded();
        for event in reply {
            out.send(event).unwrap();
        }
        events
    }
}

fn model() -> Model {
    Model {
        id: "local-model".to_string(),
        api: "openai-completions".to_string(),
        provider: "local".to_string(),
        ..Model::default()
    }
}

fn reply(stop_reason: StopReason, body: &str) -> StreamEvent {
    let text = TextPart {
        text: body.to_string(),
    };
    done(stop_reason, AssistantBlock::Text(text))
}

fn done(stop_reason: StopReason, block: AssistantBlock) -> StreamEvent {
    StreamEvent::Done {
        message: AssistantMessage {
            content: vec![block],
            api: "openai-completions".to_string(),
            provider: "local".to_string(),
            model: "local-model".to_string(),
            usage: Usage::default(),
            stop_reason,
            timestamp: 0,
        },
    }
}

fn fixture(replies: Vec<Vec<StreamEvent>>) -> Arc<Fixture> {
    Arc::new(Fixture {
        replies: Mutex::new(replies),
        asked: Mutex::new(Vec::new()),
    })
}

fn summarizer(reply: Vec<StreamEvent>, compact_at: u64) -> (Arc<Fixture>, Summarizer) {
    let fixture = Arc::new(Fixture {
        replies: Mutex::new(vec![reply]),
        asked: Mutex::new(Vec::new()),
    });
    let summarizer = Summarizer {
        model: model(),
        streamer: fixture.clone(),
        options: StreamOptions::default(),
        compact_at,
    };
    (fixture, summarizer)
}

fn user(text: &str) -> Message {
    Message::User(UserContent::Text(text.to_string()))
}

fn assistant(text: &str) -> Message {
    Message::Assistant(AssistantContent {
        parts: vec![ContentPart::Text(TextPart {
            text: text.to_string(),
        })],
        stop_reason: StopReason::Stop,
        api: "openai-completions".to_string(),
        provider: "local".to_string(),
        model: "local-model".to_string(),
    })
}

fn compact(reply: Vec<StreamEvent>) -> Compaction {
    let (_, summarizer) = summarizer(reply, 0);
    summarizer.compact(&[user("hi"), assistant("hello")], Cancel::new().done())
}

#[test]
fn a_summary_replaces_the_history_with_the_summary_and_an_acknowledgement() {
    let (fixture, summarizer) = summarizer(
        vec![reply(
            StopReason::Stop,
            "<analysis>draft <summary> notes</analysis>\n<summary>\nstate of work\n</summary>",
        )],
        0,
    );
    let history = [user("hi"), assistant("hello")];
    let Compaction::Completed { summary, history } =
        summarizer.compact(&history, Cancel::new().done())
    else {
        panic!("the summary completes");
    };
    assert_eq!(summary, "state of work");
    let Message::User(UserContent::Text(installed)) = &history[0] else {
        panic!("the summary is a user turn: {history:?}");
    };
    assert!(installed.starts_with(COMPACTED_HEADER), "{installed}");
    assert!(installed.ends_with("\n\n<summary>\nstate of work\n</summary>"));
    assert_eq!(history[1..], [assistant(COMPACTED_ACKNOWLEDGEMENT)]);

    let asked = fixture.asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].messages[..2], [user("hi"), assistant("hello")]);
    let Message::User(UserContent::Text(request)) = &asked[0].messages[2] else {
        panic!("the instructions follow the history");
    };
    assert!(request.contains("inside <summary> tags"), "{request}");
    assert_eq!(asked[0].options.max_tokens, Some(20_000));
}

#[test]
fn a_summary_keeps_the_tags_it_quotes() {
    for quoted in [
        "the <summary> tag wraps </summary> text",
        "the <analysis> tag wraps </analysis> notes",
    ] {
        let body = format!("<summary>{quoted}</summary>");
        let compaction = compact(vec![reply(StopReason::Stop, &body)]);
        let Compaction::Completed { summary, .. } = compaction else {
            panic!("the summary completes: {compaction:?}");
        };
        assert_eq!(summary, quoted);
    }
}

#[test]
fn a_reply_without_a_summary_fails_and_keeps_nothing() {
    assert_eq!(
        compact(vec![reply(
            StopReason::Stop,
            "<analysis>only notes</analysis>"
        )]),
        Compaction::Failed("the model returned an empty summary".to_string())
    );
}

#[test]
fn a_refused_or_cut_off_summary_fails_with_the_reason() {
    assert_eq!(
        compact(vec![StreamEvent::Error {
            reason: "overloaded".to_string()
        }]),
        Compaction::Failed("overloaded".to_string())
    );
    assert_eq!(
        compact(vec![reply(StopReason::Length, "<summary>half")]),
        Compaction::Failed(
            "the summary hit the output limit; try /compact with a narrower focus".to_string()
        )
    );
    assert_eq!(
        compact(Vec::new()),
        Compaction::Failed("the model returned no summary".to_string())
    );
}

#[test]
fn a_cancelled_summary_settles_cancelled() {
    let (_, summarizer) = summarizer(vec![reply(StopReason::Stop, "<summary>s</summary>")], 0);
    let cancel = Cancel::new();
    cancel.cancel();
    assert_eq!(
        summarizer.compact(&[user("hi")], cancel.done()),
        Compaction::Cancelled
    );
    assert_eq!(
        compact(vec![reply(StopReason::Aborted, "")]),
        Compaction::Cancelled
    );
}

#[test]
fn compaction_is_due_once_the_estimated_history_reaches_the_threshold() {
    let history = [user(&"a".repeat(400))];
    assert!(summarizer(Vec::new(), 140).1.due(&history));
    assert!(!summarizer(Vec::new(), 141).1.due(&history));
}

#[test]
fn a_history_that_is_only_a_summary_is_never_due() {
    let compacted = [
        user(&format!("{COMPACTED_HEADER} rest")),
        assistant(COMPACTED_ACKNOWLEDGEMENT),
    ];
    assert!(!summarizer(Vec::new(), 0).1.due(&compacted));
    let continued = [
        user(&format!("{COMPACTED_HEADER} rest")),
        assistant(COMPACTED_ACKNOWLEDGEMENT),
        user("next"),
    ];
    assert!(summarizer(Vec::new(), 0).1.due(&continued));
}

#[test]
fn auto_compact_at_keeps_a_fifth_of_a_large_window_free_and_room_for_a_reply_in_a_small_one() {
    assert_eq!(auto_compact_at(1_048_576, 393_216), 838_861);
    assert_eq!(auto_compact_at(400_000, 128_000), 320_000);
    assert_eq!(auto_compact_at(200_000, 64_000), 148_000);
    assert_eq!(auto_compact_at(128_000, 16_000), 92_000);
    assert_eq!(auto_compact_at(64_000, 8_000), 36_000);
    assert_eq!(auto_compact_at(32_000, 8_000), 16_000);
    assert_eq!(auto_compact_at(128_000, 0), 76_000);
    assert_eq!(auto_compact_at(0, 8_000), 0);
}

#[test]
fn a_run_compacts_with_the_summarizer_and_carries_on_from_the_summary() {
    let call = ToolCall {
        id: "call_1".to_string(),
        name: "read".to_string(),
        arguments: "{}".to_string(),
        thought_signature: None,
    };
    let fixture = fixture(vec![
        vec![done(StopReason::ToolUse, AssistantBlock::ToolCall(call))],
        vec![reply(StopReason::Stop, "<summary>read the file</summary>")],
        vec![reply(StopReason::Stop, "done")],
    ]);
    let summarizer = Summarizer {
        model: model(),
        streamer: fixture.clone(),
        options: StreamOptions::default(),
        compact_at: 0,
    };
    let config = Config {
        model: model(),
        streamer: fixture.clone(),
        options: StreamOptions::default(),
        max_iterations: 0,
        retry_delay: Duration::from_millis(1),
        first_byte_timeout: Duration::ZERO,
        idle_timeout: Duration::ZERO,
        compactor: Some(Arc::new(summarizer)),
    };
    let run = Run::start(Cancel::new(), config, vec![user("hi")]);
    let deadline = Instant::now() + Duration::from_secs(5);
    let result = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match run.events().recv_timeout(left).expect("the run ends") {
            Event::ToolCallRequested(call) => {
                let answer = oxap_provider::ToolResult::default();
                run.resolve_tool(&call.id, answer).unwrap();
            }
            Event::AgentEnd(result) => break result,
            Event::RunFailed(reason) => panic!("the run failed: {reason}"),
            _ => {}
        }
    };
    assert_eq!(Message::Assistant(result.final_message), assistant("done"));
    let asked = fixture.asked.lock().unwrap();
    assert_eq!(
        asked.len(),
        3,
        "the turn, the summary and the turn after it"
    );
    let carried = &asked[2].messages;
    let Message::User(UserContent::Text(installed)) = &carried[0] else {
        panic!("the next turn starts from the summary: {carried:?}");
    };
    assert!(installed.starts_with(COMPACTED_HEADER), "{installed}");
    assert!(installed.ends_with("<summary>\nread the file\n</summary>"));
    assert_eq!(
        carried[1..],
        [
            assistant(COMPACTED_ACKNOWLEDGEMENT),
            user(COMPACTED_REQUEST)
        ]
    );
}
