use crossbeam_channel::{unbounded, Receiver};
use oxap_agent::{
    Cancel, Compaction, Compactor, Config, Event, Run, Streamer, Summarizer, TurnRequest,
    COMPACTED_REQUEST,
};
use oxap_provider::{
    AssistantBlock, AssistantContent, AssistantMessage, ContentPart, Event as StreamEvent, Message,
    Model, StopReason, StreamOptions, TextPart, ToolCall, ToolResult, Usage, UserContent,
};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const HEADER: &str = "This conversation was compacted.";
const ACKNOWLEDGEMENT: &str = "Understood. I will continue from this summary and read the transcripts whenever I need a detail it leaves out.";

#[derive(Default)]
struct Scripted {
    turns: Mutex<Vec<Vec<StreamEvent>>>,
    asked: Mutex<Vec<TurnRequest>>,
}

impl Scripted {
    fn new(turns: Vec<Vec<StreamEvent>>) -> Arc<Scripted> {
        Arc::new(Scripted {
            turns: Mutex::new(turns),
            asked: Mutex::new(Vec::new()),
        })
    }
}

impl Streamer for Scripted {
    fn stream(&self, request: TurnRequest, _done: Receiver<()>) -> Receiver<StreamEvent> {
        self.asked.lock().unwrap().push(request);
        let mut turns = self.turns.lock().unwrap();
        let turn = if turns.is_empty() {
            Vec::new()
        } else {
            turns.remove(0)
        };
        let (out, events) = unbounded();
        for event in turn {
            out.send(event).unwrap();
        }
        events
    }
}

fn model(max_tokens: u32) -> Model {
    Model {
        id: "local-model".to_string(),
        api: "openai-completions".to_string(),
        provider: "local".to_string(),
        max_tokens,
        ..Model::default()
    }
}

fn summarizer(script: Arc<Scripted>, compact_at: Option<u64>) -> Summarizer {
    Summarizer {
        model: model(0),
        streamer: script,
        options: StreamOptions::default(),
        compact_at,
        first_byte_timeout: Duration::ZERO,
        idle_timeout: Duration::ZERO,
    }
}

fn reply(stop_reason: StopReason, blocks: Vec<AssistantBlock>) -> Vec<StreamEvent> {
    vec![StreamEvent::Done {
        message: AssistantMessage {
            content: blocks,
            api: "openai-completions".to_string(),
            provider: "local".to_string(),
            model: "local-model".to_string(),
            usage: Usage::default(),
            stop_reason,
            timestamp: 0,
        },
    }]
}

fn text(body: &str) -> AssistantBlock {
    AssistantBlock::Text(TextPart {
        text: body.to_string(),
    })
}

fn user(body: &str) -> Message {
    Message::User(UserContent::Text(body.to_string()))
}

fn assistant(body: &str) -> Message {
    Message::Assistant(AssistantContent {
        parts: vec![ContentPart::Text(TextPart {
            text: body.to_string(),
        })],
        stop_reason: StopReason::Stop,
        api: "openai-completions".to_string(),
        provider: "local".to_string(),
        model: "local-model".to_string(),
    })
}

fn history() -> Vec<Message> {
    vec![user("fix the parser"), assistant("on it")]
}

fn live() -> Receiver<()> {
    static LIVE: OnceLock<Cancel> = OnceLock::new();
    LIVE.get_or_init(Cancel::new).done()
}

fn installed(history: &[Message]) -> &str {
    match &history[0] {
        Message::User(UserContent::Text(text)) => text,
        other => panic!("the summary turn is a user text, not {other:?}"),
    }
}

#[test]
fn a_summary_replaces_the_history_with_the_summary_and_its_acknowledgement() {
    let script = Scripted::new(vec![reply(
        StopReason::Stop,
        vec![
            text("<analysis>draft <summary> notes</analysis>"),
            text("<summary>\nparser half done\n</summary>"),
        ],
    )]);
    let outcome = summarizer(script.clone(), None).compact(&history(), live());
    let Compaction::Completed { summary, history } = outcome else {
        panic!("the summary completes: {outcome:?}");
    };
    assert_eq!(summary, "parser half done");
    assert_eq!(history.len(), 2);
    assert!(installed(&history).starts_with(HEADER));
    assert!(installed(&history).contains("<summary>\nparser half done\n</summary>"));
    assert!(!installed(&history).contains("draft"));
    assert_eq!(history[1], assistant(ACKNOWLEDGEMENT));
}

#[test]
fn the_summary_request_carries_the_history_then_the_instructions_within_the_output_cap() {
    let script = Scripted::new(vec![reply(StopReason::Stop, vec![text("done")])]);
    summarizer(script.clone(), None).compact(&history(), live());
    let mut capped = summarizer(script.clone(), None);
    capped.model = model(8_000);
    capped.compact(&history(), live());
    let asked = script.asked.lock().unwrap();
    assert_eq!(asked[0].messages[..2], history()[..]);
    let Message::User(UserContent::Text(instructions)) = &asked[0].messages[2] else {
        panic!("the instructions are the last user turn");
    };
    assert!(instructions.contains("Organize the summary under these headings"));
    assert_eq!(asked[0].options.max_tokens, Some(20_000));
    assert_eq!(asked[1].options.max_tokens, Some(8_000));
}

#[test]
fn a_reply_with_no_summary_text_fails_and_keeps_nothing() {
    let script = Scripted::new(vec![reply(
        StopReason::Stop,
        vec![text("<analysis>only notes</analysis>")],
    )]);
    let outcome = summarizer(script, None).compact(&history(), live());
    assert_eq!(
        outcome,
        Compaction::Failed("the model returned an empty summary".to_string())
    );
}

#[test]
fn a_refused_or_cut_off_summary_fails_with_the_reason() {
    let refused = Scripted::new(vec![vec![StreamEvent::Error {
        reason: "overloaded".to_string(),
    }]]);
    let cut = Scripted::new(vec![reply(StopReason::Length, vec![text("<summary>half")])]);
    let filtered = Scripted::new(vec![reply(StopReason::ContentFilter, vec![])]);
    let silent = Scripted::new(vec![]);
    let failed = |script| match summarizer(script, None).compact(&history(), live()) {
        Compaction::Failed(reason) => reason,
        other => panic!("the summary fails: {other:?}"),
    };
    assert_eq!(failed(refused), "overloaded");
    assert_eq!(failed(cut), "the summary hit the output limit");
    assert_eq!(failed(filtered), "the provider filtered the summary");
    assert_eq!(failed(silent), "the model returned no summary");
}

struct Stalling(Vec<StreamEvent>);

impl Streamer for Stalling {
    fn stream(&self, _request: TurnRequest, done: Receiver<()>) -> Receiver<StreamEvent> {
        let (out, events) = unbounded();
        for event in self.0.clone() {
            out.send(event).unwrap();
        }
        thread::spawn(move || {
            let _ = done.recv();
            drop(out);
        });
        events
    }
}

#[test]
fn a_summary_the_provider_stalls_fails_with_the_stall_instead_of_waiting() {
    let failed = |events| {
        let mut stalling = summarizer(Scripted::new(vec![]), None);
        stalling.streamer = Arc::new(Stalling(events));
        stalling.first_byte_timeout = Duration::from_millis(20);
        stalling.idle_timeout = Duration::from_millis(20);
        match stalling.compact(&history(), live()) {
            Compaction::Failed(reason) => reason,
            other => panic!("a stalled summary fails: {other:?}"),
        }
    };
    let delta = StreamEvent::TextDelta {
        content_index: 0,
        delta: "<summary>".to_string(),
        partial: AssistantMessage {
            content: vec![],
            api: String::new(),
            provider: String::new(),
            model: String::new(),
            usage: Usage::default(),
            stop_reason: StopReason::Stop,
            timestamp: 0,
        },
    };
    assert_eq!(
        failed(vec![]),
        "the provider timed out before the first byte"
    );
    assert_eq!(failed(vec![delta]), "the provider stream timed out");
}

#[test]
fn a_cancelled_summary_settles_cancelled() {
    let cancel = Cancel::new();
    cancel.cancel();
    let script = Scripted::new(vec![vec![StreamEvent::Error {
        reason: "request cancelled".to_string(),
    }]]);
    let outcome = summarizer(script, None).compact(&history(), cancel.done());
    assert_eq!(outcome, Compaction::Cancelled);
    let aborted = Scripted::new(vec![reply(StopReason::Aborted, vec![])]);
    let outcome = summarizer(aborted, None).compact(&history(), live());
    assert_eq!(outcome, Compaction::Cancelled);
}

#[test]
fn compaction_is_due_once_the_estimated_history_reaches_the_threshold() {
    let script = Scripted::new(vec![]);
    let long = vec![user(&"a".repeat(400)), assistant("ok")];
    assert!(!summarizer(script.clone(), None).due(&long));
    assert!(summarizer(script.clone(), Some(148)).due(&long));
    assert!(!summarizer(script.clone(), Some(149)).due(&long));
    assert!(!summarizer(script.clone(), Some(1)).due(&[]));
    let compacted = vec![user(&format!("{HEADER} rest")), assistant(ACKNOWLEDGEMENT)];
    assert!(!summarizer(script, Some(1)).due(&compacted));
}

#[test]
fn a_run_with_the_summarizer_carries_on_from_the_summary() {
    let call = ToolCall {
        id: "call_1".to_string(),
        name: "read".to_string(),
        arguments: "{}".to_string(),
        thought_signature: None,
    };
    let script = Scripted::new(vec![
        reply(StopReason::ToolUse, vec![AssistantBlock::ToolCall(call)]),
        reply(
            StopReason::Stop,
            vec![text("<summary>read the file</summary>")],
        ),
        reply(StopReason::Stop, vec![text("done")]),
    ]);
    let config = Config {
        model: model(0),
        streamer: script.clone(),
        options: StreamOptions::default(),
        max_iterations: 0,
        retry_delay: Duration::from_millis(1),
        first_byte_timeout: Duration::ZERO,
        idle_timeout: Duration::ZERO,
        compactor: Some(Arc::new(summarizer(script.clone(), Some(1)))),
    };
    let run = Run::start(Cancel::new(), config, vec![user("hi")]);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ended = None;
    while ended.is_none() {
        let left = deadline.saturating_duration_since(Instant::now());
        match run.events().recv_timeout(left).expect("the run ends") {
            Event::ToolCallRequested(call) => run
                .resolve_tool(
                    &call.id,
                    ToolResult {
                        tool_call_id: call.id.clone(),
                        tool_name: call.name.clone(),
                        parts: vec![],
                        is_error: false,
                    },
                )
                .unwrap(),
            Event::CompactionEnd(outcome) => ended = Some(outcome),
            _ => {}
        }
    }
    assert!(matches!(ended, Some(Compaction::Completed { .. })));
    run.wait().unwrap();
    let asked = script.asked.lock().unwrap();
    assert_eq!(asked.len(), 3);
    let carried = &asked[2].messages;
    assert!(installed(carried).contains("<summary>\nread the file\n</summary>"));
    assert_eq!(carried[1], assistant(ACKNOWLEDGEMENT));
    assert_eq!(carried[2], user(COMPACTED_REQUEST));
}
