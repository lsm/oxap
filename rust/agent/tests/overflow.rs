use crossbeam_channel::{unbounded, Receiver};
use oxap_agent::{Cancel, Config, Rewrite, Run, RunResult, Streamer, TurnRequest};
use oxap_provider::{
    AssistantBlock, AssistantMessage, ContentPart, Event as StreamEvent, Message, Model,
    StopReason, TextPart, ToolResult, Usage, UserContent,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const WITHHELD: &str =
    "[This tool result was too large for the model's context window and was withheld.]";
const TOO_LONG: &str =
    "anthropic request failed: HTTP 400 (invalid_request_error: prompt is too long)";

struct Window {
    limit: usize,
    asked: Mutex<Vec<Vec<Message>>>,
}

impl Streamer for Window {
    fn stream(&self, request: TurnRequest, _done: Receiver<()>) -> Receiver<StreamEvent> {
        let total: usize = results(&request.messages).map(|(_, text)| text.len()).sum();
        self.asked.lock().unwrap().push(request.messages);
        let (out, events) = unbounded();
        let event = match total <= self.limit {
            true => StreamEvent::Done {
                message: AssistantMessage {
                    content: vec![AssistantBlock::Text(TextPart {
                        text: "recovered".to_string(),
                    })],
                    api: String::new(),
                    provider: String::new(),
                    model: String::new(),
                    usage: Usage::default(),
                    stop_reason: StopReason::Stop,
                    timestamp: 0,
                },
            },
            false => StreamEvent::Error {
                reason: TOO_LONG.to_string(),
            },
        };
        let _ = out.send(event);
        events
    }
}

fn results(messages: &[Message]) -> impl Iterator<Item = (&str, &str)> {
    messages.iter().filter_map(|message| match message {
        Message::ToolResult(result) => match &result.parts[0] {
            ContentPart::Text(part) => Some((result.tool_call_id.as_str(), part.text.as_str())),
            _ => None,
        },
        _ => None,
    })
}

fn result(id: &str, text: String) -> Message {
    Message::ToolResult(ToolResult {
        tool_call_id: id.to_string(),
        tool_name: "read".to_string(),
        parts: vec![ContentPart::Text(TextPart { text })],
        ..ToolResult::default()
    })
}

struct Outcome {
    window: Arc<Window>,
    result: RunResult,
}

impl Outcome {
    fn asked(&self) -> usize {
        self.window.asked.lock().unwrap().len()
    }

    fn withheld_in_last_request(&self) -> usize {
        let asked = self.window.asked.lock().unwrap();
        let last = asked.last().unwrap();
        results(last).filter(|(_, text)| *text == WITHHELD).count()
    }

    fn final_text(&self) -> String {
        match &self.result.final_message.parts[0] {
            ContentPart::Text(part) => part.text.clone(),
            other => panic!("the final message starts with {other:?}"),
        }
    }
}

fn overflow_run(limit: usize, sizes: &[usize], transform: Option<Rewrite>) -> Outcome {
    let window = Arc::new(Window {
        limit,
        asked: Mutex::new(Vec::new()),
    });
    let mut config = Config::new(Model::default(), window.clone());
    config.max_iterations = 1;
    config.retry_delay = Duration::from_secs(3600);
    config.transform_context = transform;
    let mut prompts = vec![result("small", "small output".to_string())];
    for (index, size) in sizes.iter().enumerate() {
        prompts.push(result(&format!("big-{index}"), "x".repeat(*size)));
    }
    prompts.push(Message::User(UserContent::Text("go on".to_string())));
    let run = Run::start(Cancel::new(), config, prompts);
    while run.events().recv_timeout(Duration::from_secs(5)).is_ok() {}
    let result = run.wait().expect("the run settled");
    let kept: Vec<usize> = results(&result.messages)
        .skip(1)
        .map(|(_, text)| text.len())
        .collect();
    assert_eq!(
        kept, sizes,
        "the run's own history keeps every result whole"
    );
    Outcome { window, result }
}

#[test]
fn an_overflow_withholds_the_largest_tool_result_from_the_request_and_leaves_the_history_alone() {
    let outcome = overflow_run(6000, &[5000, 9000], None);
    assert_eq!(outcome.asked(), 2);
    let asked = outcome.window.asked.lock().unwrap();
    let retried: Vec<(&str, &str)> = results(&asked[1]).collect();
    assert_eq!(retried[0], ("small", "small output"));
    assert_eq!(retried[1].1.len(), 5000);
    assert_eq!(retried[2], ("big-1", WITHHELD));
    drop(asked);
    assert_eq!(outcome.final_text(), "recovered");
}

#[test]
fn withholding_reaches_a_result_whose_id_a_context_transform_changes() {
    let rename: Rewrite = Arc::new(|messages: Vec<Message>| {
        messages
            .into_iter()
            .map(|message| match message {
                Message::ToolResult(mut result) => {
                    result.tool_call_id = "renamed".to_string();
                    Message::ToolResult(result)
                }
                other => other,
            })
            .collect()
    });
    let outcome = overflow_run(6000, &[9000], Some(rename));
    assert_eq!(outcome.asked(), 2);
    assert_eq!(outcome.withheld_in_last_request(), 1);
    assert_eq!(outcome.final_text(), "recovered");
}

#[test]
fn an_overflow_keeps_withholding_results_until_the_request_fits() {
    let outcome = overflow_run(6000, &[5000, 6000, 7000], None);
    assert_eq!(outcome.asked(), 3);
    assert_eq!(outcome.withheld_in_last_request(), 2);
    assert_eq!(outcome.final_text(), "recovered");
}

#[test]
fn withholding_stops_at_four_results_and_the_overflow_ends_the_run() {
    let outcome = overflow_run(100, &[5000; 6], None);
    assert_eq!(outcome.asked(), 5);
    assert_eq!(outcome.withheld_in_last_request(), 4);
    assert_eq!(outcome.result.final_message.stop_reason, StopReason::Error);
}

#[test]
fn an_overflow_with_no_large_tool_result_ends_the_run() {
    let outcome = overflow_run(5, &[4095], None);
    assert_eq!(outcome.asked(), 1);
    assert_eq!(outcome.result.final_message.stop_reason, StopReason::Error);
    assert!(outcome.final_text().contains("prompt is too long"));
}

const NOT_KEPT: &str = "the new input did not fit the model's context window and was not kept";

#[test]
fn an_overflow_the_new_input_never_fits_says_the_input_was_not_kept() {
    let outcome = overflow_run(5, &[4095], None);
    assert_eq!(outcome.final_text(), format!("{TOO_LONG} ({NOT_KEPT})"));
}

#[test]
fn an_overflow_answering_a_tool_result_ends_with_the_refusal_as_it_is() {
    let window = Arc::new(Window {
        limit: 0,
        asked: Mutex::new(Vec::new()),
    });
    let mut config = Config::new(Model::default(), window.clone());
    config.max_iterations = 1;
    let prompts = vec![
        Message::User(UserContent::Text("read it".to_string())),
        result("read", "small output".to_string()),
    ];
    let run = Run::start(Cancel::new(), config, prompts);
    while run.events().recv_timeout(Duration::from_secs(5)).is_ok() {}
    let result = run.wait().expect("the run settled");
    let outcome = Outcome { window, result };
    assert_eq!(outcome.final_text(), TOO_LONG);
}

struct Speaks;

impl Streamer for Speaks {
    fn stream(&self, _: TurnRequest, _done: Receiver<()>) -> Receiver<StreamEvent> {
        let (out, events) = unbounded();
        let partial = AssistantMessage {
            content: Vec::new(),
            api: String::new(),
            provider: String::new(),
            model: String::new(),
            usage: Usage::default(),
            stop_reason: StopReason::Stop,
            timestamp: 0,
        };
        let _ = out.send(StreamEvent::TextDelta {
            content_index: 0,
            delta: "par".to_string(),
            partial,
        });
        let _ = out.send(StreamEvent::Error {
            reason: TOO_LONG.to_string(),
        });
        events
    }
}

#[test]
fn an_overflow_after_output_was_shown_ends_with_the_refusal_as_it_is() {
    let mut config = Config::new(Model::default(), Arc::new(Speaks));
    config.max_iterations = 1;
    let prompts = vec![Message::User(UserContent::Text("go on".to_string()))];
    let run = Run::start(Cancel::new(), config, prompts);
    while run.events().recv_timeout(Duration::from_secs(5)).is_ok() {}
    let result = run.wait().expect("the run settled");
    match &result.final_message.parts[0] {
        ContentPart::Text(part) => assert_eq!(part.text, TOO_LONG),
        other => panic!("the final message starts with {other:?}"),
    }
}
