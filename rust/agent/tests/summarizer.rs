use crossbeam_channel::{unbounded, Receiver};
use oxap_agent::{
    Cancel, Compaction, Compactor, Config, Event, Run, Streamer, Summarizer, TurnRequest,
    COMPACTED_REQUEST,
};
use oxap_provider::{
    AssistantBlock, AssistantContent, AssistantMessage, ContentPart, Event as StreamEvent,
    ImagePart, Message, Model, StopReason, StreamOptions, TextPart, ThinkingPart, ToolCall,
    ToolResult, Usage, UserContent,
};
use serde_json::{json, Value};
use std::fs;
use std::path::Path;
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
        system_prompt: None,
        api_key: None,
        get_api_key: None,
        session_id: None,
        thinking_budgets: None,
        compact_at,
        first_byte_timeout: Duration::ZERO,
        idle_timeout: Duration::ZERO,
        transcript_dir: None,
        transcripts: Mutex::default(),
        focus: Mutex::default(),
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
    let Compaction::Completed {
        summary, history, ..
    } = outcome
    else {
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
fn the_summary_request_sends_the_sixty_second_retry_limit() {
    let script = Scripted::new(vec![reply(StopReason::Stop, vec![text("done")])]);
    summarizer(script.clone(), None).compact(&history(), live());
    let asked = script.asked.lock().unwrap();
    assert_eq!(asked[0].max_retry_delay, Duration::from_secs(60));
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
        system_prompt: None,
        streamer: script.clone(),
        options: StreamOptions::default(),
        tools: Vec::new(),
        compact_tool_output: false,
        max_iterations: 0,
        retry_delay: Duration::from_millis(1),
        max_retry_delay: Duration::ZERO,
        first_byte_timeout: Duration::ZERO,
        idle_timeout: Duration::ZERO,
        compactor: Some(Arc::new(summarizer(script.clone(), Some(1)))),
        gate: None,
        steering_messages: None,
        follow_up_messages: None,
        prompts_are_steering: false,
        notice: None,
        transform_context: None,
        convert_to_llm: None,
        next_model: None,
        tool_output_middleware: None,
        rewrite_tool_args: None,
        raise_max_tokens_on_cut_off: false,
        api_key: None,
        get_api_key: None,
        session_id: None,
        thinking_budgets: None,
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
                        ..ToolResult::default()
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

fn overflow() -> Vec<StreamEvent> {
    vec![StreamEvent::Error {
        reason: "prompt is too long: 215000 tokens > 200000 maximum".to_string(),
    }]
}

fn long_history() -> Vec<Message> {
    vec![
        user(&"a".repeat(40_000)),
        assistant("read it"),
        user("recent question"),
        assistant("recent answer"),
    ]
}

#[test]
fn a_history_too_long_for_the_window_is_summarized_from_the_latest_user_turn_that_fits() {
    let script = Scripted::new(vec![reply(
        StopReason::Stop,
        vec![text("<summary>recent</summary>")],
    )]);
    let mut windowed = summarizer(script.clone(), None);
    windowed.model.context_window = 2_000;
    windowed.model.max_tokens = 100;
    let Compaction::Completed { history, .. } = windowed.compact(&long_history(), live()) else {
        panic!("the summary completes");
    };
    let asked = script.asked.lock().unwrap();
    assert_eq!(asked[0].messages[..2], long_history()[2..]);
    assert!(installed(&history).contains("did not fit in one request"));
}

#[test]
fn a_window_too_small_for_the_latest_turn_fails_without_asking() {
    let script = Scripted::new(vec![]);
    let mut windowed = summarizer(script.clone(), None);
    windowed.model.context_window = 100;
    let outcome = windowed.compact(&long_history(), live());
    assert_eq!(
        outcome,
        Compaction::Failed(
            "the latest turn alone does not fit in the model's context window".to_string()
        )
    );
    assert!(script.asked.lock().unwrap().is_empty());
}

#[test]
fn an_overflow_refusal_retries_with_three_quarters_of_what_was_sent() {
    let script = Scripted::new(vec![
        overflow(),
        reply(StopReason::Stop, vec![text("<summary>recent</summary>")]),
    ]);
    let Compaction::Completed { history, .. } =
        summarizer(script.clone(), None).compact(&long_history(), live())
    else {
        panic!("the retried summary completes");
    };
    let asked = script.asked.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0].messages[..4], long_history()[..]);
    assert_eq!(asked[1].messages[..2], long_history()[2..]);
    assert!(installed(&history).contains("did not fit in one request"));
}

#[test]
fn overflow_refusals_stop_after_three_attempts_and_other_refusals_after_one() {
    let turns = || {
        vec![
            user(&"a".repeat(4_000)),
            user(&"b".repeat(4_000)),
            user(&"c".repeat(4_000)),
            user(&"d".repeat(4_000)),
        ]
    };
    let script = Scripted::new(vec![overflow(), overflow(), overflow(), overflow()]);
    let outcome = summarizer(script.clone(), None).compact(&turns(), live());
    assert_eq!(
        outcome,
        Compaction::Failed("prompt is too long: 215000 tokens > 200000 maximum".to_string())
    );
    assert_eq!(script.asked.lock().unwrap().len(), 3);
    let refused = Scripted::new(vec![
        vec![StreamEvent::Error {
            reason: "overloaded".to_string(),
        }],
        overflow(),
    ]);
    summarizer(refused.clone(), None).compact(&turns(), live());
    assert_eq!(refused.asked.lock().unwrap().len(), 1);
}

#[test]
fn the_installed_summary_lists_every_transcript_and_a_whole_history_notes_no_truncation() {
    let script = Scripted::new(vec![reply(
        StopReason::Stop,
        vec![text("<summary>done</summary>")],
    )]);
    let saved = summarizer(script, None);
    *saved.transcripts.lock().unwrap() = vec![
        "/s/id/compaction-1.jsonl".to_string(),
        "/s/id/compaction-2.jsonl".to_string(),
    ];
    let Compaction::Completed { history, .. } = saved.compact(&history(), live()) else {
        panic!("the summary completes");
    };
    let text = installed(&history);
    assert!(text.contains("- /s/id/compaction-1.jsonl\n- /s/id/compaction-2.jsonl\n"));
    assert!(text.contains("search or read these files instead of guessing"));
    assert!(!text.contains("did not fit"));
}

fn done_summary() -> Vec<StreamEvent> {
    reply(StopReason::Stop, vec![text("<summary>done</summary>")])
}

fn lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn each_compaction_saves_the_history_it_replaces_and_lists_every_saved_transcript() {
    let dir = tempfile::tempdir().unwrap();
    let refused = vec![StreamEvent::Error {
        reason: "overloaded".to_string(),
    }];
    let script = Scripted::new(vec![done_summary(), refused, done_summary()]);
    let mut saving = summarizer(script, None);
    saving.transcript_dir = Some(dir.path().join("session"));
    let first = dir.path().join("session").join("compaction-1.jsonl");
    let second = dir.path().join("session").join("compaction-2.jsonl");
    let Compaction::Completed {
        transcript,
        history: compacted,
        ..
    } = saving.compact(&history(), live())
    else {
        panic!("the first summary completes");
    };
    assert_eq!(transcript.as_deref(), first.to_str());
    assert_eq!(
        lines(&first),
        vec![
            json!({"role": "user", "text": "fix the parser"}),
            json!({"role": "assistant", "text": "on it"}),
        ]
    );
    assert!(installed(&compacted).contains(&format!("- {}\n", first.display())));
    let mut continued = compacted.clone();
    continued.push(user("now the lexer"));
    assert!(matches!(
        saving.compact(&continued, live()),
        Compaction::Failed(_)
    ));
    let Compaction::Completed {
        transcript,
        history: recompacted,
        ..
    } = saving.compact(&continued, live())
    else {
        panic!("the retried summary completes");
    };
    assert_eq!(transcript.as_deref(), second.to_str());
    assert_eq!(lines(&second).len(), 3);
    assert!(lines(&second)[0]["text"]
        .as_str()
        .unwrap()
        .starts_with(HEADER));
    assert!(installed(&recompacted).contains(&format!(
        "- {}\n- {}\n",
        first.display(),
        second.display()
    )));
}

#[test]
fn a_transcript_keeps_text_thinking_tool_calls_errors_and_counts_images() {
    let dir = tempfile::tempdir().unwrap();
    let mut saving = summarizer(Scripted::new(vec![done_summary()]), None);
    saving.transcript_dir = Some(dir.path().to_path_buf());
    let history = vec![
        Message::User(UserContent::Parts(vec![
            ContentPart::Text(TextPart {
                text: "look".to_string(),
            }),
            ContentPart::Image(ImagePart {
                data: "AAAA".to_string(),
                media_type: "image/png".to_string(),
            }),
            ContentPart::Text(TextPart {
                text: "here".to_string(),
            }),
        ])),
        Message::Assistant(AssistantContent {
            parts: vec![
                ContentPart::Thinking(ThinkingPart {
                    thinking: "plan".to_string(),
                    ..ThinkingPart::default()
                }),
                ContentPart::Text(TextPart {
                    text: "listing".to_string(),
                }),
                ContentPart::ToolCall(ToolCall {
                    id: "c1".to_string(),
                    name: "shell".to_string(),
                    arguments: "{}".to_string(),
                    ..ToolCall::default()
                }),
            ],
            stop_reason: StopReason::ToolUse,
            api: String::new(),
            provider: String::new(),
            model: String::new(),
        }),
        Message::ToolResult(ToolResult {
            tool_call_id: "c1".to_string(),
            tool_name: "shell".to_string(),
            parts: vec![ContentPart::Text(TextPart {
                text: "denied".to_string(),
            })],
            is_error: true,
            ..ToolResult::default()
        }),
    ];
    let Compaction::Completed {
        transcript: Some(path),
        ..
    } = saving.compact(&history, live())
    else {
        panic!("the summary completes with a transcript");
    };
    assert_eq!(
        lines(Path::new(&path)),
        vec![
            json!({"role": "user", "text": "look\nhere", "images": 1}),
            json!({"role": "assistant", "text": "listing", "thinking": "plan", "tool_calls": [{"id": "c1", "name": "shell", "arguments": "{}"}]}),
            json!({"role": "tool_result", "tool_call_id": "c1", "tool_name": "shell", "text": "denied", "is_error": true}),
        ]
    );
}

#[test]
fn a_requested_focus_makes_compaction_due_once_and_closes_the_instructions() {
    let script = Scripted::new(vec![done_summary(), done_summary()]);
    let manual = summarizer(script.clone(), None);
    assert!(!manual.due(&history()));
    manual.request_compaction("  the parser rewrite \n");
    assert!(manual.due(&history()));
    manual.compact(&history(), live());
    assert!(!manual.due(&history()), "a request is used once");
    manual.request_compaction("");
    assert!(
        manual.due(&history()),
        "a request without a focus still compacts"
    );
    manual.compact(&history(), live());
    let asked = script.asked.lock().unwrap();
    let request = |turn: &TurnRequest| match turn.messages.last() {
        Some(Message::User(UserContent::Text(text))) => text.clone(),
        other => panic!("the instructions are the last user turn, not {other:?}"),
    };
    let focused = request(&asked[0]);
    assert!(focused.starts_with("The conversation above is about to be compacted"));
    assert!(focused.ends_with("\n\nThe user asked for the summary to focus on: the parser rewrite"));
    assert!(!request(&asked[1]).contains("focus on"));
}

#[test]
fn a_request_on_an_already_compacted_history_is_dropped() {
    let script = Scripted::new(vec![done_summary()]);
    let manual = summarizer(script, None);
    let Compaction::Completed {
        history: compacted, ..
    } = manual.compact(&history(), live())
    else {
        panic!("the summary completes");
    };
    manual.request_compaction("anything");
    assert!(!manual.due(&compacted));
    assert!(
        !manual.due(&history()),
        "the dropped request does not come back"
    );
}
