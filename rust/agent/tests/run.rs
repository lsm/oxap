use crossbeam_channel::{unbounded, Receiver};
use oxap_agent::{
    ApiKey, ArgsRewrite, Cancel, Compaction, Compactor, Config, Event, Gate, NextModel, Notice,
    OutputMiddleware, Queue, Rewrite, Run, Streamer, Termination, ThinkingBudgets, TurnRequest,
    COMPACTED_REQUEST, CONTINUE_REQUEST, REJECTED, SKIPPED_FOR_STEERING,
};
use oxap_provider::{
    AssistantBlock, AssistantMessage, ContentPart, Event as StreamEvent, Message, Model,
    StopReason, StreamOptions, TextPart, Tool, ToolCall, ToolResult, Usage, UserContent,
};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone)]
enum Turn {
    Events(Vec<StreamEvent>),
    HoldAfterDelta(String),
    Hold(Vec<StreamEvent>),
    RefuseOnCancel(String),
    CancelAfter(Vec<StreamEvent>, Cancel),
}

#[derive(Default)]
struct Scripted {
    turns: Mutex<Vec<Turn>>,
    asked: Mutex<Vec<Vec<Message>>>,
    requests: Mutex<Vec<(String, Option<u32>)>>,
    tools: Mutex<Vec<Vec<String>>>,
    sent: Mutex<Vec<Sent>>,
}

type Sent = (
    Option<String>,
    Option<String>,
    Option<ThinkingBudgets>,
    Duration,
);

impl Scripted {
    fn new(turns: Vec<Turn>) -> Arc<Scripted> {
        Arc::new(Scripted {
            turns: Mutex::new(turns),
            asked: Mutex::new(Vec::new()),
            requests: Mutex::new(Vec::new()),
            tools: Mutex::new(Vec::new()),
            sent: Mutex::new(Vec::new()),
        })
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

impl Streamer for Scripted {
    fn stream(&self, request: TurnRequest, done: Receiver<()>) -> Receiver<StreamEvent> {
        self.requests
            .lock()
            .unwrap()
            .push((request.model.id.clone(), request.options.max_tokens));
        self.tools
            .lock()
            .unwrap()
            .push(request.tools.iter().map(|tool| tool.name.clone()).collect());
        self.sent.lock().unwrap().push((
            request.api_key.clone(),
            request.session_id.clone(),
            request.thinking_budgets,
            request.max_retry_delay,
        ));
        self.asked.lock().unwrap().push(request.messages);
        let mut turns = self.turns.lock().unwrap();
        let turn = if turns.is_empty() {
            Turn::Events(Vec::new())
        } else {
            turns.remove(0)
        };
        let (out, events) = unbounded();
        thread::spawn(move || match turn {
            Turn::Events(events) => {
                for event in events {
                    let _ = out.send(event);
                }
            }
            Turn::HoldAfterDelta(body) => {
                let _ = out.send(delta(&body));
                let _ = done.recv();
            }
            Turn::Hold(events) => {
                for event in events {
                    let _ = out.send(event);
                }
                let _ = done.recv();
            }
            Turn::RefuseOnCancel(reason) => {
                let _ = done.recv();
                let _ = out.send(StreamEvent::Error { reason });
            }
            Turn::CancelAfter(events, cancel) => {
                for event in events {
                    let _ = out.send(event);
                }
                cancel.cancel();
                let _ = done.recv();
            }
        });
        events
    }
}

fn delta(body: &str) -> StreamEvent {
    StreamEvent::TextDelta {
        content_index: 0,
        delta: body.to_string(),
        partial: message(StopReason::Stop, ""),
    }
}

fn message(stop_reason: StopReason, body: &str) -> AssistantMessage {
    AssistantMessage {
        content: vec![AssistantBlock::Text(TextPart {
            text: body.to_string(),
        })],
        api: "openai-completions".to_string(),
        provider: "local".to_string(),
        model: "local-model".to_string(),
        usage: Usage::default(),
        stop_reason,
        timestamp: 0,
    }
}

fn text_turn(body: &str) -> Turn {
    Turn::Events(vec![
        delta(body),
        StreamEvent::Done {
            message: message(StopReason::Stop, body),
        },
    ])
}

fn config(streamer: Arc<Scripted>) -> Config {
    Config {
        model: Model {
            id: "local-model".to_string(),
            api: "openai-completions".to_string(),
            provider: "local".to_string(),
            ..Model::default()
        },
        system_prompt: None,
        streamer,
        options: StreamOptions::default(),
        tools: Vec::new(),
        compact_tool_output: false,
        max_iterations: 0,
        retry_delay: Duration::from_millis(1),
        max_retry_delay: Duration::ZERO,
        first_byte_timeout: Duration::ZERO,
        idle_timeout: Duration::ZERO,
        compactor: None,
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
    }
}

fn prompts(body: &str) -> Vec<Message> {
    vec![Message::User(UserContent::Text(body.to_string()))]
}

fn drain_acting(run: &Run, act: impl Fn(&Event)) -> Vec<Event> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut out = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match run.events().recv_timeout(left) {
            Ok(event) => {
                act(&event);
                out.push(event);
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return out,
            Err(_) => panic!("the run did not end within five seconds: {}", kinds(&out)),
        }
    }
}

fn drain(run: &Run) -> Vec<Event> {
    drain_acting(run, |_| {})
}

fn kinds(events: &[Event]) -> String {
    events.iter().map(Event::kind).collect::<Vec<_>>().join(" ")
}

fn terminal_of(events: &[Event]) -> &Event {
    let found: Vec<&Event> = events.iter().filter(|event| event.is_terminal()).collect();
    assert_eq!(
        found.len(),
        1,
        "a run ends with exactly one terminal: {}",
        kinds(events)
    );
    assert!(
        events.last().unwrap().is_terminal(),
        "the terminal is the last event: {}",
        kinds(events)
    );
    found[0]
}

fn text_of(content: &oxap_provider::AssistantContent) -> &str {
    match &content.parts[0] {
        ContentPart::Text(part) => &part.text,
        other => panic!("the reply's first part is {other:?}, want text"),
    }
}

#[test]
fn a_text_run_streams_its_deltas_and_ends_once() {
    let script = Scripted::new(vec![text_turn("hello there")]);
    let run = Run::start(Cancel::new(), config(script), prompts("hi"));
    let events = drain(&run);
    assert_eq!(
        kinds(&events),
        "message_start message_end agent_start turn_start context_usage text_delta reply_end turn_end agent_end"
    );
    let Event::AgentEnd(result) = terminal_of(&events) else {
        panic!("a run that answered ends with agent_end");
    };
    assert_eq!(result.termination, Termination::Clean);
    assert_eq!(result.final_message.stop_reason, StopReason::Stop);
    assert_eq!(text_of(&result.final_message), "hello there");
    assert_eq!(result.messages.len(), 2, "the prompt and the reply");
    assert_eq!(result.turns, 1);
    assert_eq!(run.wait().as_ref(), Some(result));
    assert_eq!(run.err(), None);
}

#[test]
fn a_provider_that_refuses_ends_the_run_rather_than_failing_it() {
    let script = Scripted::new(vec![Turn::Events(vec![StreamEvent::Error {
        reason: "the provider refused the request".to_string(),
    }])]);
    let run = Run::start(Cancel::new(), config(script), prompts("hi"));
    let events = drain(&run);
    let Event::AgentEnd(result) = terminal_of(&events) else {
        panic!("a refusal ends with agent_end: {}", kinds(&events));
    };
    assert_eq!(result.final_message.stop_reason, StopReason::Error);
    assert_eq!(
        text_of(&result.final_message),
        "the provider refused the request"
    );
    assert_eq!(result.termination, Termination::Clean);
    assert_eq!(run.err(), None);
}

#[test]
fn a_stream_that_closes_without_a_terminal_fails_the_run() {
    for turn in [
        Turn::Events(Vec::new()),
        Turn::Events(vec![delta("half a th")]),
    ] {
        let script = Scripted::new(vec![turn]);
        let run = Run::start(Cancel::new(), config(script), prompts("hi"));
        let events = drain(&run);
        assert!(
            matches!(terminal_of(&events), Event::RunFailed(_)),
            "a stream that dropped its terminal ends with {}",
            kinds(&events)
        );
        assert!(run
            .err()
            .is_some_and(|err| err.contains("closed without a terminal")));
        assert_eq!(run.result(), None);
    }
}

#[test]
fn a_run_cancelled_mid_turn_settles_as_cancelled_not_failed() {
    let script = Scripted::new(vec![Turn::HoldAfterDelta("half".to_string())]);
    let run = Run::start(Cancel::new(), config(script), prompts("hi"));
    let events = drain_acting(&run, |event| {
        if matches!(event, Event::TextDelta(_)) {
            run.cancel();
        }
    });
    let Event::AgentEnd(result) = terminal_of(&events) else {
        panic!("a cancelled run ends with agent_end: {}", kinds(&events));
    };
    assert_eq!(result.termination, Termination::Cancelled);
    assert_eq!(result.turns, 1);
    assert_eq!(run.err(), None);
}

#[test]
fn a_run_cancelled_before_its_first_turn_ends_once_without_asking_the_model() {
    let script = Scripted::new(vec![text_turn("hi")]);
    let cancel = Cancel::new();
    cancel.cancel();
    let run = Run::start(cancel, config(script.clone()), prompts("hi"));
    let events = drain(&run);
    let Event::AgentEnd(result) = terminal_of(&events) else {
        panic!("a cancelled run ends with agent_end: {}", kinds(&events));
    };
    assert_eq!(result.termination, Termination::Cancelled);
    assert_eq!(result.turns, 0);
    assert_eq!(script.asked(), 0);
}

#[test]
fn a_finished_run_leaves_its_callers_cancel_usable_for_the_next_run() {
    let script = Scripted::new(vec![text_turn("one"), text_turn("two")]);
    let cancel = Cancel::new();
    for _ in 0..2 {
        let run = Run::start(cancel.clone(), config(script.clone()), prompts("hi"));
        let events = drain(&run);
        let Event::AgentEnd(result) = terminal_of(&events) else {
            panic!(
                "a run that answered ends with agent_end: {}",
                kinds(&events)
            );
        };
        assert_eq!(result.termination, Termination::Clean);
        assert!(
            !cancel.is_cancelled(),
            "a finished run cancelled its caller's handle"
        );
    }
    assert_eq!(script.asked(), 2);
}

#[test]
fn cancelling_the_callers_handle_mid_turn_cancels_the_run() {
    let script = Scripted::new(vec![Turn::HoldAfterDelta("half".to_string())]);
    let cancel = Cancel::new();
    let run = Run::start(cancel.clone(), config(script), prompts("hi"));
    let events = drain_acting(&run, |event| {
        if matches!(event, Event::TextDelta(_)) {
            cancel.cancel();
        }
    });
    let Event::AgentEnd(result) = terminal_of(&events) else {
        panic!("a cancelled run ends with agent_end: {}", kinds(&events));
    };
    assert_eq!(result.termination, Termination::Cancelled);
}

#[test]
fn a_run_with_no_message_fails_rather_than_asking_the_model() {
    let script = Scripted::new(vec![text_turn("hi")]);
    let run = Run::start(Cancel::new(), config(script.clone()), Vec::new());
    let events = drain(&run);
    assert_eq!(kinds(&events), "run_failed");
    assert!(run.err().is_some());
    assert_eq!(script.asked(), 0);
}

#[test]
fn the_model_is_asked_with_the_prompts_the_run_started_with() {
    let script = Scripted::new(vec![text_turn("hi")]);
    let run = Run::start(Cancel::new(), config(script.clone()), prompts("hello"));
    drain(&run);
    assert_eq!(*script.asked.lock().unwrap(), vec![prompts("hello")]);
}

fn many_deltas(count: usize) -> Turn {
    let mut events: Vec<StreamEvent> = (0..count).map(|index| delta(&index.to_string())).collect();
    events.push(StreamEvent::Done {
        message: message(StopReason::Stop, "done"),
    });
    Turn::Events(events)
}

#[test]
fn no_event_is_lost_to_a_reader_that_falls_behind() {
    let script = Scripted::new(vec![many_deltas(200)]);
    let run = Run::start(Cancel::new(), config(script), prompts("hi"));
    thread::sleep(Duration::from_millis(50));
    let events = drain(&run);
    let deltas = events
        .iter()
        .filter(|event| matches!(event, Event::TextDelta(_)))
        .count();
    assert_eq!(deltas, 200);
    assert!(matches!(terminal_of(&events), Event::AgentEnd(_)));
}

#[test]
fn a_cancelled_run_settles_onto_a_full_buffer_nobody_is_reading() {
    let script = Scripted::new(vec![many_deltas(200)]);
    let run = Run::start(Cancel::new(), config(script), prompts("hi"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while run.events().len() < 63 {
        assert!(Instant::now() < deadline, "the buffer never filled");
        thread::sleep(Duration::from_millis(1));
    }
    run.cancel();
    let run = Arc::new(run);
    let (waited, finished) = unbounded();
    let waiting = Arc::clone(&run);
    thread::spawn(move || waited.send(waiting.wait().is_some()).is_ok());
    assert!(
        finished.recv_timeout(Duration::from_secs(5)).is_ok(),
        "a cancelled run with a full buffer never finished"
    );
    let events = drain(&run);
    let Event::AgentEnd(result) = terminal_of(&events) else {
        panic!("a cancelled run ends with agent_end: {}", kinds(&events));
    };
    assert_eq!(result.termination, Termination::Cancelled);
}

fn call(id: &str, name: &str) -> ToolCall {
    ToolCall {
        id: id.to_string(),
        name: name.to_string(),
        arguments: "{}".to_string(),
        thought_signature: None,
    }
}

fn calls_turn(stop_reason: StopReason, calls: &[ToolCall]) -> Turn {
    let mut reply = message(stop_reason, "");
    reply.content = calls
        .iter()
        .cloned()
        .map(AssistantBlock::ToolCall)
        .collect();
    Turn::Events(vec![StreamEvent::Done { message: reply }])
}

fn tool_turn(id: &str, name: &str) -> Turn {
    calls_turn(StopReason::ToolUse, &[call(id, name)])
}

fn answer(body: &str) -> ToolResult {
    ToolResult {
        parts: vec![ContentPart::Text(TextPart {
            text: body.to_string(),
        })],
        ..ToolResult::default()
    }
}

fn results_of(run: &Run) -> Vec<ToolResult> {
    run.wait()
        .expect("the run settled")
        .messages
        .into_iter()
        .filter_map(|message| match message {
            Message::ToolResult(result) => Some(result),
            _ => None,
        })
        .collect()
}

fn result_text(result: &ToolResult) -> &str {
    match &result.parts[0] {
        ContentPart::Text(part) => &part.text,
        other => panic!("the result's first part is {other:?}, want text"),
    }
}

fn asked_ids(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::ToolCallRequested(call) => Some(call.id.clone()),
            _ => None,
        })
        .collect()
}

fn answering(run: &Run, body: &str) -> Vec<Event> {
    drain_acting(run, |event| {
        if let Event::ToolCallRequested(call) = event {
            run.resolve_tool(&call.id, answer(body)).unwrap();
        }
    })
}

#[test]
fn a_call_the_caller_answers_becomes_a_message_and_the_run_keeps_going() {
    let script = Scripted::new(vec![tool_turn("call_1", "read"), text_turn("I read it.")]);
    let run = Run::start(Cancel::new(), config(script.clone()), prompts("read a"));
    let events = answering(&run, "a");
    let Event::AgentEnd(result) = terminal_of(&events) else {
        panic!(
            "a run that got its tool answered ends with agent_end: {}",
            kinds(&events)
        );
    };
    assert_eq!(result.turns, 2);
    assert_eq!(result.termination, Termination::Clean);
    assert_eq!(text_of(&result.final_message), "I read it.");
    let asked = script.asked.lock().unwrap();
    assert_eq!(asked.len(), 2);
    let Message::ToolResult(sent) = &asked[1][2] else {
        panic!(
            "the second turn carried {:?}, want the caller's result",
            asked[1]
        );
    };
    assert_eq!(result_text(sent), "a");
    assert!(!sent.is_error);
}

#[test]
fn a_call_the_caller_answers_is_announced_as_resolved() {
    let script = Scripted::new(vec![tool_turn("call_1", "read"), text_turn("done")]);
    let run = Run::start(Cancel::new(), config(script), prompts("read a"));
    let events = answering(&run, "a");
    let resolved: Vec<&str> = events
        .iter()
        .filter_map(|event| match event {
            Event::ToolCallResolved { call, result, .. } => {
                assert_eq!(result.tool_call_id, call.id);
                Some(call.id.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(asked_ids(&events), vec!["call_1"]);
    assert_eq!(resolved, vec!["call_1"]);
}

#[test]
fn the_answer_is_correlated_by_the_loops_call_not_the_callers() {
    let script = Scripted::new(vec![tool_turn("call_1", "read"), text_turn("done")]);
    let run = Run::start(Cancel::new(), config(script), prompts("read a"));
    drain_acting(&run, |event| {
        if let Event::ToolCallRequested(call) = event {
            let mut own = answer("a");
            own.tool_call_id = "something_else".to_string();
            own.tool_name = "a_tool_that_was_never_called".to_string();
            run.resolve_tool(&call.id, own).unwrap();
        }
    });
    let results = results_of(&run);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].tool_call_id, "call_1");
    assert_eq!(results[0].tool_name, "read");
}

#[test]
fn every_call_in_a_reply_is_asked_for_in_order_and_answered() {
    let both = calls_turn(
        StopReason::ToolUse,
        &[call("call_1", "read"), call("call_2", "read")],
    );
    let script = Scripted::new(vec![both, text_turn("read both")]);
    let run = Run::start(Cancel::new(), config(script), prompts("read a and b"));
    let events = answering(&run, "ok");
    assert_eq!(asked_ids(&events), vec!["call_1", "call_2"]);
    assert_eq!(run.wait().unwrap().turns, 2);
    assert_eq!(results_of(&run).len(), 2);
}

#[test]
fn resolving_a_call_no_one_is_waiting_on_is_refused_by_name() {
    let script = Scripted::new(vec![text_turn("hello")]);
    let run = Run::start(Cancel::new(), config(script), prompts("hi"));
    drain(&run);
    let err = run
        .resolve_tool("call_nonexistent", answer(""))
        .expect_err("an answer nobody waits on must be refused");
    assert!(err.contains("call_nonexistent"), "{err}");
}

fn assert_answered_for_the_model(turn: Turn, said: &str) {
    assert_gated_for_the_model(turn, None, said);
}

fn assert_gated_for_the_model(turn: Turn, gate: Option<Arc<dyn Gate>>, said: &str) {
    let script = Scripted::new(vec![turn, text_turn("done")]);
    let mut config = config(script.clone());
    config.gate = gate;
    let run = Run::start(Cancel::new(), config, prompts("go"));
    let events = drain(&run);
    assert!(
        asked_ids(&events).is_empty(),
        "a call the loop answered itself reached the caller: {}",
        kinds(&events)
    );
    let results = results_of(&run);
    assert_eq!(results.len(), 1);
    assert!(results[0].is_error);
    assert!(
        result_text(&results[0]).contains(said),
        "{}",
        result_text(&results[0])
    );
    assert_eq!(script.asked(), 2, "the model is told and asked again");
}

#[test]
fn a_cut_off_call_is_answered_for_the_model_and_never_asked_for() {
    assert_answered_for_the_model(
        calls_turn(StopReason::Length, &[call("call_1", "write")]),
        "output token limit",
    );
}

#[test]
fn a_call_with_no_name_is_answered_for_the_model_and_never_asked_for() {
    assert_answered_for_the_model(tool_turn("call_1", ""), "named no tool");
}

#[test]
fn a_call_with_no_id_is_answered_for_the_model_and_never_asked_for() {
    assert_answered_for_the_model(tool_turn("", "Read"), "no id");
}

#[test]
fn a_run_cancelled_while_a_call_waits_settles_cancelled_and_answers_every_call() {
    for _ in 0..20 {
        let three = calls_turn(
            StopReason::ToolUse,
            &[
                call("call_1", "read"),
                call("call_2", "write"),
                call("call_3", "write"),
            ],
        );
        let script = Scripted::new(vec![three, text_turn("done")]);
        let run = Run::start(Cancel::new(), config(script.clone()), prompts("go"));
        let events = drain_acting(&run, |event| {
            if matches!(event, Event::ToolCallRequested(_)) {
                run.cancel();
            }
        });
        let Event::AgentEnd(result) = terminal_of(&events) else {
            panic!("a cancelled run ends with agent_end: {}", kinds(&events));
        };
        assert_eq!(result.termination, Termination::Cancelled);
        assert_eq!(run.err(), None);
        assert_eq!(asked_ids(&events), vec!["call_1"]);
        let cancelled = events
            .iter()
            .filter(
                |event| matches!(event, Event::ToolCallCancelled { result, .. } if result.is_error),
            )
            .count();
        assert_eq!(cancelled, 1, "{}", kinds(&events));
        let results = results_of(&run);
        let ids: Vec<&str> = results
            .iter()
            .map(|result| result.tool_call_id.as_str())
            .collect();
        assert_eq!(ids, vec!["call_1", "call_2", "call_3"]);
        assert!(results
            .iter()
            .all(|result| result.is_error && result_text(result).contains("cancelled")));
        assert_eq!(script.asked(), 1);
    }
}

#[test]
fn an_answer_given_right_after_the_callers_cancel_is_dropped_and_no_turn_follows() {
    for _ in 0..50 {
        let script = Scripted::new(vec![tool_turn("call_1", "read"), text_turn("done")]);
        let cancel = Cancel::new();
        let run = Run::start(cancel.clone(), config(script.clone()), prompts("go"));
        let events = drain_acting(&run, |event| {
            if matches!(event, Event::ToolCallRequested(_)) {
                cancel.cancel();
                let _refused_once_seen = run.resolve_tool("call_1", answer("late"));
            }
        });
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::ToolCallCancelled { .. })),
            "{}",
            kinds(&events)
        );
        assert_eq!(script.asked(), 1);
    }
}

#[test]
fn an_answer_arriving_after_a_cancel_is_refused_rather_than_blocking() {
    let script = Scripted::new(vec![tool_turn("call_1", "read")]);
    let run = Run::start(Cancel::new(), config(script), prompts("read a"));
    let events = drain_acting(&run, |event| {
        if matches!(event, Event::ToolCallRequested(_)) {
            run.cancel();
        }
    });
    terminal_of(&events);
    let err = run
        .resolve_tool("call_1", answer("late"))
        .expect_err("an answer to a cancelled run must be refused");
    assert!(err.contains("call_1"), "{err}");
}

#[test]
fn a_turn_limit_stops_a_run_that_keeps_calling_tools() {
    let script = Scripted::new(vec![
        tool_turn("call_1", "read"),
        tool_turn("call_2", "read"),
        tool_turn("call_3", "read"),
    ]);
    let mut limited = config(script.clone());
    limited.max_iterations = 2;
    let run = Run::start(Cancel::new(), limited, prompts("go"));
    let events = answering(&run, "ok");
    let Event::AgentEnd(result) = terminal_of(&events) else {
        panic!(
            "a run at its turn limit ends with agent_end: {}",
            kinds(&events)
        );
    };
    assert_eq!(result.termination, Termination::MaxTurns);
    assert_eq!(result.turns, 2);
    assert_eq!(script.asked(), 2);
}

#[test]
fn a_turn_limit_is_reached_only_by_a_run_that_keeps_going() {
    let script = Scripted::new(vec![tool_turn("call_1", "read"), text_turn("done")]);
    let mut limited = config(script);
    limited.max_iterations = 2;
    let run = Run::start(Cancel::new(), limited, prompts("go"));
    answering(&run, "ok");
    let result = run.wait().unwrap();
    assert_eq!(result.termination, Termination::Clean);
    assert_eq!(result.turns, 2);
}

#[test]
fn a_run_with_no_turn_limit_keeps_going_until_the_model_answers() {
    let mut turns: Vec<Turn> = (0..5)
        .map(|index| tool_turn(&format!("call_{index}"), "read"))
        .collect();
    turns.push(text_turn("done"));
    let script = Scripted::new(turns);
    let run = Run::start(Cancel::new(), config(script), prompts("go"));
    answering(&run, "ok");
    let result = run.wait().unwrap();
    assert_eq!(result.termination, Termination::Clean);
    assert_eq!(result.turns, 6);
}

fn refusal(reason: &str) -> Turn {
    Turn::Events(vec![StreamEvent::Error {
        reason: reason.to_string(),
    }])
}

fn final_text(run: &Run) -> String {
    text_of(&run.wait().unwrap().final_message).to_string()
}

#[test]
fn a_transient_failure_before_any_output_is_retried_from_the_same_history() {
    let script = Scripted::new(vec![
        refusal("read error"),
        refusal("read error"),
        text_turn("recovered"),
    ]);
    let run = Run::start(Cancel::new(), config(script.clone()), prompts("hi"));
    let events = drain(&run);
    assert!(matches!(terminal_of(&events), Event::AgentEnd(_)));
    assert_eq!(final_text(&run), "recovered");
    let asked = script.asked.lock().unwrap();
    assert_eq!(asked.len(), 3);
    assert!(asked.iter().all(|messages| messages == &asked[0]));
}

#[test]
fn a_turn_is_retried_at_most_twice() {
    let script = Scripted::new(vec![refusal("read error"); 4]);
    let run = Run::start(Cancel::new(), config(script.clone()), prompts("hi"));
    drain(&run);
    assert_eq!(script.asked(), 3);
    assert_eq!(final_text(&run), "read error");
}

#[test]
fn a_failure_after_visible_output_is_not_retried() {
    let script = Scripted::new(vec![
        Turn::Events(vec![
            delta("half"),
            StreamEvent::Error {
                reason: "read error".to_string(),
            },
        ]),
        text_turn("again"),
    ]);
    let run = Run::start(Cancel::new(), config(script.clone()), prompts("hi"));
    drain(&run);
    assert_eq!(script.asked(), 1, "watchers already saw this attempt");
}

#[test]
fn a_fatal_failure_is_not_retried() {
    let script = Scripted::new(vec![refusal("provider said no"), text_turn("again")]);
    let run = Run::start(Cancel::new(), config(script.clone()), prompts("hi"));
    drain(&run);
    assert_eq!(script.asked(), 1);
}

#[test]
fn a_cancel_during_the_retry_wait_starts_no_further_attempt() {
    let script = Scripted::new(vec![refusal("read error"), text_turn("again")]);
    let mut waiting = config(script.clone());
    waiting.retry_delay = Duration::from_secs(3600);
    let cancel = Cancel::new();
    let run = Run::start(cancel.clone(), waiting, prompts("hi"));
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(20));
        cancel.cancel();
    });
    drain(&run);
    assert_eq!(script.asked(), 1);
    assert_eq!(final_text(&run), "the run was cancelled");
    assert_eq!(run.result().unwrap().termination, Termination::Cancelled);
}

#[test]
fn a_provider_silent_past_the_first_byte_limit_is_retried() {
    let script = Scripted::new(vec![Turn::Hold(Vec::new()), text_turn("recovered")]);
    let mut limited = config(script.clone());
    limited.first_byte_timeout = Duration::from_millis(20);
    let run = Run::start(Cancel::new(), limited, prompts("hi"));
    drain(&run);
    assert_eq!(script.asked(), 2);
    assert_eq!(final_text(&run), "recovered");
}

#[test]
fn a_stream_whose_only_events_are_its_start_and_keepalives_still_times_out() {
    let opening = vec![
        StreamEvent::Start {
            partial: message(StopReason::Stop, ""),
        },
        StreamEvent::Keepalive,
    ];
    let script = Scripted::new(vec![Turn::Hold(opening); 3]);
    let mut limited = config(script.clone());
    limited.first_byte_timeout = Duration::from_millis(20);
    let run = Run::start(Cancel::new(), limited, prompts("hi"));
    drain(&run);
    assert_eq!(script.asked(), 3);
    assert_eq!(
        final_text(&run),
        "the provider timed out before the first byte"
    );
}

#[test]
fn a_refusal_that_arrives_after_the_watchdog_keeps_its_own_reason() {
    let script = Scripted::new(vec![
        Turn::RefuseOnCancel("HTTP 401 (bad key)".to_string()),
        text_turn("again"),
    ]);
    let mut limited = config(script.clone());
    limited.first_byte_timeout = Duration::from_millis(10);
    let run = Run::start(Cancel::new(), limited, prompts("hi"));
    drain(&run);
    assert_eq!(script.asked(), 1, "a 401 is fatal");
    assert_eq!(final_text(&run), "HTTP 401 (bad key)");
}

#[test]
fn a_cancel_the_watchdog_caused_still_counts_as_a_timeout() {
    let script = Scripted::new(vec![
        Turn::RefuseOnCancel("request cancelled".to_string());
        3
    ]);
    let mut limited = config(script.clone());
    limited.first_byte_timeout = Duration::from_millis(10);
    let run = Run::start(Cancel::new(), limited, prompts("hi"));
    drain(&run);
    assert_eq!(script.asked(), 3, "a timeout is retried");
    assert_ne!(final_text(&run), "request cancelled");
}

#[test]
fn a_stream_that_goes_silent_after_output_fails_at_the_idle_limit() {
    let script = Scripted::new(vec![Turn::Hold(vec![delta("half")]), text_turn("again")]);
    let mut limited = config(script.clone());
    limited.idle_timeout = Duration::from_millis(20);
    let run = Run::start(Cancel::new(), limited, prompts("hi"));
    drain(&run);
    assert_eq!(script.asked(), 1, "output was already shown");
    assert_eq!(final_text(&run), "the provider stream timed out");
    assert_eq!(run.result().unwrap().termination, Termination::Clean);
}

struct Summarizer {
    due: bool,
    outcome: Compaction,
    wait_for_cancel: bool,
    seen: Mutex<Vec<Vec<Message>>>,
}

impl Summarizer {
    fn new(due: bool, outcome: Compaction) -> Arc<Summarizer> {
        Arc::new(Summarizer {
            due,
            outcome,
            wait_for_cancel: false,
            seen: Mutex::new(Vec::new()),
        })
    }
}

impl Compactor for Summarizer {
    fn due(&self, _history: &[Message]) -> bool {
        self.due
    }

    fn compact(&self, history: &[Message], done: Receiver<()>) -> Compaction {
        self.seen.lock().unwrap().push(history.to_vec());
        if self.wait_for_cancel {
            let _ = done.recv();
        }
        self.outcome.clone()
    }
}

fn summary_history() -> Vec<Message> {
    vec![
        Message::User(UserContent::Text("the summary".to_string())),
        Message::Assistant(reply_content("understood")),
    ]
}

fn reply_content(body: &str) -> oxap_provider::AssistantContent {
    oxap_provider::AssistantContent {
        parts: vec![ContentPart::Text(TextPart {
            text: body.to_string(),
        })],
        stop_reason: StopReason::Stop,
        api: "openai-completions".to_string(),
        provider: "local".to_string(),
        model: "local-model".to_string(),
    }
}

fn compacting_run(summarizer: Arc<Summarizer>) -> (Arc<Scripted>, Run) {
    let script = Scripted::new(vec![tool_turn("call_1", "read"), text_turn("done")]);
    let mut compacting = config(script.clone());
    compacting.compactor = Some(summarizer);
    let run = Run::start(Cancel::new(), compacting, prompts("hi"));
    (script, run)
}

#[test]
fn a_due_compaction_replaces_the_history_between_turns_and_asks_the_model_to_carry_on() {
    let summarizer = Summarizer::new(
        true,
        Compaction::Completed {
            summary: "the summary".to_string(),
            history: summary_history(),
            transcript: None,
        },
    );
    let (script, run) = compacting_run(summarizer.clone());
    let events = answering(&run, "contents");
    assert_eq!(
        kinds(&events),
        "message_start message_end agent_start turn_start context_usage reply_end tool_call_requested tool_call_resolved turn_end message_start message_end compaction_start compaction_end message_start message_end turn_start context_usage text_delta reply_end turn_end agent_end"
    );
    let seen = summarizer.seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "compaction runs once, between the turns");
    assert_eq!(seen[0].len(), 3, "the prompt, the call and its result");
    let mut carried = summary_history();
    carried.push(Message::User(UserContent::Text(
        COMPACTED_REQUEST.to_string(),
    )));
    assert_eq!(script.asked.lock().unwrap()[1], carried);
    let result = run.wait().unwrap();
    assert_eq!(
        result.messages.len(),
        4,
        "the summary, its reply, the request and the answer"
    );
    assert_eq!(text_of(&result.final_message), "done");
}

#[test]
fn compaction_is_not_tried_before_the_first_turn() {
    let summarizer = Summarizer::new(true, Compaction::Cancelled);
    let script = Scripted::new(vec![text_turn("hello")]);
    let mut compacting = config(script);
    compacting.compactor = Some(summarizer.clone());
    let run = Run::start(Cancel::new(), compacting, prompts("hi"));
    let events = drain(&run);
    assert!(!kinds(&events).contains("compaction"), "{}", kinds(&events));
    assert!(summarizer.seen.lock().unwrap().is_empty());
}

#[test]
fn a_compaction_that_is_not_due_is_neither_run_nor_announced() {
    let summarizer = Summarizer::new(false, Compaction::Cancelled);
    let (script, run) = compacting_run(summarizer.clone());
    let events = answering(&run, "contents");
    assert!(!kinds(&events).contains("compaction"), "{}", kinds(&events));
    assert!(summarizer.seen.lock().unwrap().is_empty());
    assert_eq!(script.asked.lock().unwrap()[1].len(), 3);
}

#[test]
fn a_failed_compaction_is_announced_and_keeps_the_history() {
    let summarizer = Summarizer::new(true, Compaction::Failed("too long".to_string()));
    let (script, run) = compacting_run(summarizer);
    let events = answering(&run, "contents");
    assert!(events.contains(&Event::CompactionEnd(Compaction::Failed(
        "too long".to_string()
    ))));
    let asked = script.asked.lock().unwrap();
    assert_eq!(asked[1].len(), 3, "the history is untouched");
    assert_eq!(asked[1][..1], asked[0][..]);
    assert_eq!(run.result().unwrap().termination, Termination::Clean);
}

#[test]
fn a_cancel_during_compaction_settles_cancelled_without_asking_again() {
    let summarizer = Arc::new(Summarizer {
        due: true,
        outcome: Compaction::Cancelled,
        wait_for_cancel: true,
        seen: Mutex::new(Vec::new()),
    });
    let (script, run) = compacting_run(summarizer);
    let events = drain_acting(&run, |event| match event {
        Event::ToolCallRequested(call) => run.resolve_tool(&call.id, answer("x")).unwrap(),
        Event::CompactionStart => run.cancel(),
        _ => {}
    });
    assert!(events.contains(&Event::CompactionEnd(Compaction::Cancelled)));
    assert_eq!(script.asked(), 1, "no turn follows a cancelled compaction");
    let Event::AgentEnd(result) = terminal_of(&events) else {
        panic!("a cancelled run ends with agent_end: {}", kinds(&events));
    };
    assert_eq!(result.termination, Termination::Cancelled);
}

struct Refusing {
    names: Vec<&'static str>,
    seen: Mutex<Vec<String>>,
}

impl Refusing {
    fn new(names: &[&'static str]) -> Arc<Refusing> {
        Arc::new(Refusing {
            names: names.to_vec(),
            seen: Mutex::new(Vec::new()),
        })
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

impl Gate for Refusing {
    fn approves(&self, call: &ToolCall) -> bool {
        self.seen.lock().unwrap().push(call.id.clone());
        !self.names.contains(&call.name.as_str())
    }
}

#[test]
fn a_call_the_gate_rejects_is_answered_for_the_model_and_never_asked_for() {
    let gate = Refusing::new(&["write"]);
    assert_gated_for_the_model(tool_turn("call_1", "write"), Some(gate.clone()), REJECTED);
    assert_eq!(gate.seen(), vec!["call_1"]);
}

#[test]
fn a_gated_call_is_announced_before_the_gate_sees_it_and_a_rejected_one_is_resolved() {
    let script = Scripted::new(vec![tool_turn("call_1", "write"), text_turn("done")]);
    let mut config = config(script);
    config.gate = Some(Refusing::new(&["write"]));
    let run = Run::start(Cancel::new(), config, prompts("go"));
    let events = drain(&run);
    let calls: Vec<&Event> = events
        .iter()
        .filter(|event| event.kind().starts_with("tool_call"))
        .collect();
    let [Event::ToolCallGated(gated), Event::ToolCallResolved { call, result, .. }] = calls[..]
    else {
        panic!("{}", kinds(&events));
    };
    assert_eq!((gated.id.as_str(), call.id.as_str()), ("call_1", "call_1"));
    assert!(result.is_error);
    assert_eq!(result_text(result), REJECTED);
}

#[test]
fn a_call_rejected_because_the_run_was_cancelled_is_cancelled() {
    struct Cancelling(Cancel);
    impl Gate for Cancelling {
        fn approves(&self, _: &ToolCall) -> bool {
            self.0.cancel();
            false
        }
    }
    let parent = Cancel::new();
    let mut config = config(Scripted::new(vec![tool_turn("call_1", "write")]));
    config.gate = Some(Arc::new(Cancelling(parent.clone())));
    let run = Run::start(parent, config, prompts("go"));
    let events = drain(&run);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::ToolCallCancelled { .. })),
        "{}",
        kinds(&events)
    );
    assert_eq!(run.wait().unwrap().termination, Termination::Cancelled);
}

#[test]
fn only_the_calls_the_gate_rejects_are_kept_from_the_caller() {
    let both = calls_turn(
        StopReason::ToolUse,
        &[call("call_1", "write"), call("call_2", "read")],
    );
    let script = Scripted::new(vec![both, text_turn("done")]);
    let gate = Refusing::new(&["write"]);
    let mut config = config(script.clone());
    config.gate = Some(gate.clone() as Arc<dyn Gate>);
    let run = Run::start(Cancel::new(), config, prompts("go"));
    let events = answering(&run, "read it");
    assert_eq!(gate.seen(), vec!["call_1", "call_2"]);
    assert_eq!(asked_ids(&events), vec!["call_2"]);
    let results = results_of(&run);
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].tool_call_id, "call_1");
    assert!(results[0].is_error);
    assert_eq!(result_text(&results[0]), REJECTED);
    assert_eq!(result_text(&results[1]), "read it");
    assert!(!results[1].is_error);
    assert_eq!(script.asked(), 2, "a rejection does not end the run");
}

#[test]
fn a_cut_off_call_is_refused_before_the_gate_is_asked() {
    let gate = Refusing::new(&[]);
    assert_gated_for_the_model(
        calls_turn(StopReason::Length, &[call("call_1", "write")]),
        Some(gate.clone()),
        "output token limit",
    );
    assert!(gate.seen().is_empty(), "{:?}", gate.seen());
}

#[test]
fn a_run_cancelled_before_its_calls_are_handled_never_asks_the_gate() {
    let parent = Cancel::new();
    let Turn::Events(reply) = tool_turn("call_1", "write") else {
        unreachable!()
    };
    let script = Scripted::new(vec![Turn::CancelAfter(reply, parent.clone())]);
    let gate = Refusing::new(&[]);
    let mut config = config(script.clone());
    config.gate = Some(gate.clone() as Arc<dyn Gate>);
    let run = Run::start(parent, config, prompts("go"));
    let events = drain(&run);
    assert!(gate.seen().is_empty(), "{:?}", gate.seen());
    assert!(asked_ids(&events).is_empty(), "{}", kinds(&events));
    let Event::AgentEnd(result) = terminal_of(&events) else {
        panic!("a cancelled run ends with agent_end: {}", kinds(&events));
    };
    assert_eq!(result.termination, Termination::Cancelled);
    let results = results_of(&run);
    assert_eq!(results.len(), 1);
    assert!(results[0].is_error);
    assert!(
        result_text(&results[0]).contains("cancelled"),
        "{}",
        result_text(&results[0])
    );
}

#[cfg(unix)]
mod permission {
    use super::*;
    use oxap_agent::Permission;
    use oxap_tools::permission::{Approval, Engine, Operation};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn asking(engine: Engine, answer: Approval) -> (Engine, Arc<AtomicUsize>) {
        let asked = Arc::new(AtomicUsize::new(0));
        let counter = asked.clone();
        let engine = engine.with_approver(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            answer
        });
        (engine, asked)
    }

    fn file_call(name: &str, path: &str) -> ToolCall {
        ToolCall {
            arguments: format!(r#"{{"workspace_root":"/workspace","path":"{path}"}}"#),
            ..call("call_1", name)
        }
    }

    fn through(engine: Engine, call: ToolCall) -> (Vec<String>, ToolResult) {
        gated(Permission::new(engine), call)
    }

    fn gated(permission: Permission, call: ToolCall) -> (Vec<String>, ToolResult) {
        let script = Scripted::new(vec![
            calls_turn(StopReason::ToolUse, &[call]),
            text_turn("done"),
        ]);
        let mut config = config(script);
        config.gate = Some(Arc::new(permission));
        let run = Run::start(Cancel::new(), config, prompts("go"));
        let events = answering(&run, "ran");
        let mut results = results_of(&run);
        assert_eq!(results.len(), 1);
        (asked_ids(&events), results.remove(0))
    }

    #[test]
    fn a_call_the_policy_denies_is_rejected_without_asking_the_approver() {
        let (engine, asked) = asking(Engine::new("/workspace"), Approval::Approve);
        let (ran, result) = through(engine, file_call("write", "/etc/hosts"));
        assert!(ran.is_empty(), "{ran:?}");
        assert_eq!(result_text(&result), REJECTED);
        assert_eq!(asked.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_call_the_policy_allows_runs_without_asking_the_approver() {
        let (engine, asked) = asking(Engine::new("/workspace"), Approval::Reject);
        let (ran, result) = through(engine, file_call("read", "a.txt"));
        assert_eq!(ran, vec!["call_1"]);
        assert_eq!(result_text(&result), "ran");
        assert_eq!(asked.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_call_the_policy_prompts_for_runs_only_when_the_approver_approves() {
        for (answer, runs) in [(Approval::Approve, true), (Approval::Reject, false)] {
            let (engine, asked) = asking(Engine::new("/workspace"), answer);
            let (ran, result) = through(engine, file_call("write", "a.txt"));
            assert_eq!(!ran.is_empty(), runs, "{answer:?}");
            assert_eq!(result_text(&result) == REJECTED, !runs, "{answer:?}");
            assert_eq!(asked.load(Ordering::SeqCst), 1, "{answer:?}");
        }
    }

    #[test]
    fn a_tool_declared_read_runs_without_asking_whatever_its_name_says() {
        let (engine, asked) = asking(Engine::new("/workspace"), Approval::Reject);
        let permission = Permission::new(engine).declare("frobnicate", Operation::Read);
        let (ran, result) = gated(permission, file_call("frobnicate", "a.txt"));
        assert_eq!(ran, vec!["call_1"]);
        assert_eq!(result_text(&result), "ran");
        assert_eq!(asked.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_tool_declared_destructive_is_rejected_without_asking_whatever_its_name_says() {
        let (engine, asked) = asking(Engine::new("/workspace"), Approval::Approve);
        let permission = Permission::new(engine).declare("list_rows", Operation::Destructive);
        let (ran, result) = gated(permission, file_call("list_rows", "a.txt"));
        assert!(ran.is_empty(), "{ran:?}");
        assert_eq!(result_text(&result), REJECTED);
        assert_eq!(asked.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_tool_declared_write_asks_the_approver_even_when_its_name_reads() {
        let (engine, asked) = asking(Engine::new("/workspace"), Approval::Reject);
        let permission = Permission::new(engine).declare("read_receipt", Operation::Write);
        let (ran, result) = gated(permission, file_call("read_receipt", "a.txt"));
        assert!(ran.is_empty(), "{ran:?}");
        assert_eq!(result_text(&result), REJECTED);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_prompted_call_with_no_approver_is_rejected() {
        let (ran, result) = through(Engine::new("/workspace"), file_call("write", "a.txt"));
        assert!(ran.is_empty(), "{ran:?}");
        assert_eq!(result_text(&result), REJECTED);
    }

    #[test]
    fn an_always_answer_is_remembered_by_the_next_engine_opened_on_the_store() {
        for (answer, runs) in [
            (Approval::ApproveAlways, true),
            (Approval::RejectAlways, false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let store = dir.path().join("permissions.json");
            let (engine, asked) = asking(Engine::open("/workspace", &store).unwrap(), answer);
            let (ran, _) = through(engine, file_call("write", "a.txt"));
            assert_eq!(!ran.is_empty(), runs, "{answer:?}");
            assert_eq!(asked.load(Ordering::SeqCst), 1, "{answer:?}");
            let reopened = Engine::open("/workspace", &store).unwrap();
            let (engine, asked) = asking(reopened, Approval::Reject);
            let (ran, result) = through(engine, file_call("write", "a.txt"));
            assert_eq!(!ran.is_empty(), runs, "{answer:?}");
            assert_eq!(result_text(&result) == REJECTED, !runs, "{answer:?}");
            assert_eq!(asked.load(Ordering::SeqCst), 0, "{answer:?}");
        }
    }
}

mod steering {
    use super::*;
    use std::collections::VecDeque;

    fn user(body: &str) -> Message {
        Message::User(UserContent::Text(body.to_string()))
    }

    fn queue(batches: Vec<Vec<&str>>) -> Option<Queue> {
        let batches: VecDeque<Vec<Message>> = batches
            .into_iter()
            .map(|batch| batch.into_iter().map(user).collect())
            .collect();
        let batches = Mutex::new(batches);
        Some(Arc::new(move || {
            batches.lock().unwrap().pop_front().unwrap_or_default()
        }))
    }

    fn ended(events: &[Event]) -> Vec<(Message, bool)> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::MessageEnd { message, steering } => Some((message.clone(), *steering)),
                _ => None,
            })
            .collect()
    }

    fn last_asked(script: &Scripted, request: usize) -> Message {
        script.asked.lock().unwrap()[request]
            .last()
            .unwrap()
            .clone()
    }

    #[test]
    fn prompts_end_as_steering_only_when_the_config_says_they_are() {
        for steering in [false, true] {
            let mut config = config(Scripted::new(vec![text_turn("done")]));
            config.prompts_are_steering = steering;
            let run = Run::start(Cancel::new(), config, prompts("go"));
            let events = drain(&run);
            assert_eq!(ended(&events)[0], (user("go"), steering));
        }
    }

    #[test]
    fn a_message_steered_in_before_a_turn_reaches_the_model_in_that_turn() {
        let script = Scripted::new(vec![text_turn("done")]);
        let mut config = config(script.clone());
        config.steering_messages = queue(vec![vec!["also this"]]);
        let run = Run::start(Cancel::new(), config, prompts("go"));
        let events = drain(&run);
        assert!(ended(&events).contains(&(user("also this"), true)));
        assert_eq!(script.asked(), 1);
        assert_eq!(
            script.asked.lock().unwrap()[0],
            vec![user("go"), user("also this")]
        );
    }

    #[test]
    fn a_message_steered_in_after_an_answer_asks_the_model_again() {
        let script = Scripted::new(vec![text_turn("first"), text_turn("second")]);
        let mut config = config(script.clone());
        config.steering_messages = queue(vec![vec![], vec!["one more"]]);
        let run = Run::start(Cancel::new(), config, prompts("go"));
        let events = drain(&run);
        assert!(ended(&events).contains(&(user("one more"), true)));
        assert_eq!(script.asked(), 2);
        assert_eq!(last_asked(&script, 1), user("one more"));
        assert_eq!(final_text(&run), "second");
    }

    #[test]
    fn a_follow_up_after_an_answer_asks_the_model_again_as_an_ordinary_message() {
        let script = Scripted::new(vec![text_turn("first"), text_turn("second")]);
        let mut config = config(script.clone());
        config.follow_up_messages = queue(vec![vec!["next"]]);
        let run = Run::start(Cancel::new(), config, prompts("go"));
        let events = drain(&run);
        assert!(ended(&events).contains(&(user("next"), false)));
        assert_eq!(script.asked(), 2);
        assert_eq!(last_asked(&script, 1), user("next"));
    }

    #[test]
    fn a_steered_message_takes_the_next_turn_before_a_follow_up() {
        let script = Scripted::new(vec![text_turn("a"), text_turn("b"), text_turn("c")]);
        let mut config = config(script.clone());
        config.steering_messages = queue(vec![vec![], vec!["steer"]]);
        config.follow_up_messages = queue(vec![vec!["follow"]]);
        let run = Run::start(Cancel::new(), config, prompts("go"));
        drain(&run);
        assert_eq!(script.asked(), 3);
        assert_eq!(last_asked(&script, 1), user("steer"));
        assert_eq!(last_asked(&script, 2), user("follow"));
    }

    #[test]
    fn a_message_steered_in_after_a_tool_call_skips_the_rest_of_the_reply() {
        let script = Scripted::new(vec![
            calls_turn(
                StopReason::ToolUse,
                &[call("call_1", "read"), call("call_2", "read")],
            ),
            text_turn("done"),
        ]);
        let mut config = config(script.clone());
        config.steering_messages = queue(vec![vec![], vec!["stop"]]);
        let run = Run::start(Cancel::new(), config, prompts("go"));
        let events = answering(&run, "ran");
        assert_eq!(asked_ids(&events), vec!["call_1".to_string()]);
        let results = results_of(&run);
        assert_eq!(results.len(), 2);
        assert_eq!(result_text(&results[0]), "ran");
        assert!(results[1].is_error);
        assert_eq!(results[1].tool_call_id, "call_2");
        assert_eq!(result_text(&results[1]), SKIPPED_FOR_STEERING);
        assert_eq!(script.asked(), 2);
        assert_eq!(last_asked(&script, 1), user("stop"));
    }
}

mod hooks {
    use super::*;
    use std::collections::VecDeque;

    fn user(body: &str) -> Message {
        Message::User(UserContent::Text(body.to_string()))
    }

    fn notices(bodies: Vec<Option<&str>>) -> Option<Notice> {
        let bodies: VecDeque<Option<Message>> = bodies.into_iter().map(|b| b.map(user)).collect();
        let bodies = Mutex::new(bodies);
        Some(Arc::new(move || {
            bodies.lock().unwrap().pop_front().flatten()
        }))
    }

    fn asked(script: &Scripted, request: usize) -> Vec<Message> {
        script.asked.lock().unwrap()[request].clone()
    }

    #[test]
    fn a_notice_before_a_turn_reaches_the_model_in_that_turn_as_an_ordinary_message() {
        let script = Scripted::new(vec![text_turn("done")]);
        let mut config = config(script.clone());
        config.notice = notices(vec![Some("heads up")]);
        let run = Run::start(Cancel::new(), config, prompts("go"));
        let events = drain(&run);
        assert!(events.iter().any(|event| matches!(event,
            Event::MessageEnd { message, steering: false } if *message == user("heads up"))));
        assert_eq!(asked(&script, 0), vec![user("go"), user("heads up")]);
        assert_eq!(run.result().unwrap().messages[1], user("heads up"));
    }

    #[test]
    fn a_notice_after_an_answer_asks_the_model_again_before_a_follow_up() {
        let script = Scripted::new(vec![text_turn("a"), text_turn("b"), text_turn("c")]);
        let mut config = config(script.clone());
        config.notice = notices(vec![None, Some("notice")]);
        config.follow_up_messages = Some(Arc::new(|| vec![user("follow")]));
        config.max_iterations = 3;
        let run = Run::start(Cancel::new(), config, prompts("go"));
        drain(&run);
        assert_eq!(script.asked(), 3);
        assert_eq!(asked(&script, 1).last().unwrap(), &user("notice"));
        assert_eq!(asked(&script, 2).last().unwrap(), &user("follow"));
    }

    #[test]
    fn the_request_is_transformed_then_converted_without_changing_the_history() {
        let script = Scripted::new(vec![text_turn("done")]);
        let mut config = config(script.clone());
        let transform: Rewrite = Arc::new(|mut messages: Vec<Message>| {
            messages.push(user("transformed"));
            messages
        });
        let convert: Rewrite =
            Arc::new(|messages: Vec<Message>| messages.into_iter().rev().take(1).collect());
        config.transform_context = Some(transform);
        config.convert_to_llm = Some(convert);
        let run = Run::start(Cancel::new(), config, prompts("go"));
        drain(&run);
        assert_eq!(asked(&script, 0), vec![user("transformed")]);
        let history = run.result().unwrap().messages;
        assert_eq!(history.len(), 2);
        assert_eq!(history[0], user("go"));
    }
}

mod next_model {
    use super::*;
    use std::collections::VecDeque;

    fn model(id: &str, max_tokens: u32) -> Model {
        Model {
            id: id.to_string(),
            api: "openai-completions".to_string(),
            provider: "local".to_string(),
            max_tokens,
            ..Model::default()
        }
    }

    fn switching(models: Vec<Option<Model>>) -> Option<NextModel> {
        let models = Mutex::new(VecDeque::from(models));
        Some(Arc::new(move || {
            models.lock().unwrap().pop_front().flatten()
        }))
    }

    fn requests(script: &Scripted) -> Vec<(String, Option<u32>)> {
        script.requests.lock().unwrap().clone()
    }

    #[test]
    fn a_next_model_answers_every_turn_after_the_first_until_another_is_chosen() {
        let script = Scripted::new(vec![
            tool_turn("call_1", "read"),
            tool_turn("call_2", "read"),
            refusal("provider said no"),
        ]);
        let mut config = config(script.clone());
        config.next_model = switching(vec![Some(model("other-model", 0)), None]);
        let run = Run::start(Cancel::new(), config, prompts("go"));
        answering(&run, "ran");
        let asked: Vec<String> = requests(&script).into_iter().map(|(id, _)| id).collect();
        assert_eq!(asked, vec!["local-model", "other-model", "other-model"]);
        assert_eq!(run.result().unwrap().final_message.model, "other-model");
    }

    #[test]
    fn a_switched_model_caps_the_requested_output_at_its_own_limit() {
        for (limit, sent) in [(500, Some(500)), (4000, Some(1000)), (0, Some(1000))] {
            let script = Scripted::new(vec![tool_turn("call_1", "read"), text_turn("done")]);
            let mut config = config(script.clone());
            config.options.max_tokens = Some(1000);
            config.next_model = switching(vec![Some(model("other-model", limit))]);
            let run = Run::start(Cancel::new(), config, prompts("go"));
            answering(&run, "ran");
            let caps: Vec<Option<u32>> =
                requests(&script).into_iter().map(|(_, cap)| cap).collect();
            assert_eq!(caps, vec![Some(1000), sent], "limit {limit}");
        }
    }
}

mod output_middleware {
    use super::*;

    fn shaping() -> (Option<OutputMiddleware>, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let middleware: OutputMiddleware =
            Arc::new(move |call: &ToolCall, result: &mut ToolResult| {
                record.lock().unwrap().push(call.id.clone());
                let text = format!("shaped {}", result_text(result));
                result.parts = vec![ContentPart::Text(TextPart { text })];
            });
        (Some(middleware), seen)
    }

    #[test]
    fn an_answered_result_reaches_the_caller_and_the_model_as_the_middleware_shaped_it() {
        let script = Scripted::new(vec![tool_turn("call_1", "read"), text_turn("done")]);
        let mut config = config(script.clone());
        let (middleware, seen) = shaping();
        config.tool_output_middleware = middleware;
        let run = Run::start(Cancel::new(), config, prompts("go"));
        let events = answering(&run, "raw");
        let resolved: Vec<String> = events
            .iter()
            .filter_map(|event| match event {
                Event::ToolCallResolved { result, .. } => Some(result_text(result).to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(resolved, vec!["shaped raw"]);
        assert_eq!(result_text(&results_of(&run)[0]), "shaped raw");
        let sent = script.asked.lock().unwrap()[1].last().unwrap().clone();
        let Message::ToolResult(sent) = sent else {
            panic!("the second request ends with {sent:?}, want the tool result");
        };
        assert_eq!(result_text(&sent), "shaped raw");
        assert_eq!(*seen.lock().unwrap(), vec!["call_1"]);
    }

    #[test]
    fn a_result_the_loop_writes_for_a_refused_call_is_shaped_too() {
        let script = Scripted::new(vec![
            calls_turn(StopReason::Length, &[call("call_1", "read")]),
            text_turn("done"),
        ]);
        let mut config = config(script);
        let (middleware, seen) = shaping();
        config.tool_output_middleware = middleware;
        let run = Run::start(Cancel::new(), config, prompts("go"));
        drain(&run);
        assert!(result_text(&results_of(&run)[0]).starts_with("shaped Tool call"));
        assert_eq!(*seen.lock().unwrap(), vec!["call_1"]);
    }

    #[test]
    fn a_call_skipped_for_steering_is_answered_without_the_middleware() {
        let script = Scripted::new(vec![
            calls_turn(
                StopReason::ToolUse,
                &[call("call_1", "read"), call("call_2", "read")],
            ),
            text_turn("done"),
        ]);
        let mut config = config(script);
        let (middleware, seen) = shaping();
        config.tool_output_middleware = middleware;
        let steered = Mutex::new(vec![
            vec![],
            vec![Message::User(UserContent::Text("stop".to_string()))],
        ]);
        config.steering_messages = Some(Arc::new(move || {
            let mut steered = steered.lock().unwrap();
            if steered.is_empty() {
                Vec::new()
            } else {
                steered.remove(0)
            }
        }));
        let run = Run::start(Cancel::new(), config, prompts("go"));
        answering(&run, "ran");
        let results = results_of(&run);
        assert_eq!(result_text(&results[0]), "shaped ran");
        assert_eq!(result_text(&results[1]), SKIPPED_FOR_STEERING);
        assert_eq!(*seen.lock().unwrap(), vec!["call_1"]);
    }
}

mod rewrite_tool_args {
    use super::*;

    struct Seeing(Mutex<Vec<String>>);

    impl Gate for Seeing {
        fn approves(&self, call: &ToolCall) -> bool {
            self.0.lock().unwrap().push(call.arguments.clone());
            true
        }
    }

    type Asked = Arc<Mutex<Vec<(String, String)>>>;

    fn rewriting(to: Option<&'static str>) -> (Option<ArgsRewrite>, Asked) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let record = asked.clone();
        let rewrite: ArgsRewrite = Arc::new(move |name: &str, arguments: &str| {
            record
                .lock()
                .unwrap()
                .push((name.to_string(), arguments.to_string()));
            to.map(str::to_string)
        });
        (Some(rewrite), asked)
    }

    fn requested_arguments(events: &[Event]) -> Vec<String> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::ToolCallRequested(call) => Some(call.arguments.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn rewritten_arguments_reach_the_gate_and_the_caller_while_the_history_keeps_the_models() {
        let script = Scripted::new(vec![tool_turn("call_1", "read"), text_turn("done")]);
        let mut config = config(script);
        let (rewrite, asked) = rewriting(Some(r#"{"path":"b"}"#));
        config.rewrite_tool_args = rewrite;
        let gate = Arc::new(Seeing(Mutex::new(Vec::new())));
        config.gate = Some(gate.clone() as Arc<dyn Gate>);
        let run = Run::start(Cancel::new(), config, prompts("go"));
        let events = answering(&run, "ran");
        assert_eq!(
            *asked.lock().unwrap(),
            vec![("read".to_string(), "{}".to_string())]
        );
        assert_eq!(*gate.0.lock().unwrap(), vec![r#"{"path":"b"}"#]);
        assert_eq!(requested_arguments(&events), vec![r#"{"path":"b"}"#]);
        let messages = run.result().unwrap().messages;
        let Message::Assistant(reply) = &messages[1] else {
            panic!(
                "the history's second message is {:?}, want the reply",
                messages[1]
            );
        };
        let ContentPart::ToolCall(kept) = &reply.parts[0] else {
            panic!(
                "the reply's first part is {:?}, want the call",
                reply.parts[0]
            );
        };
        assert_eq!(kept.arguments, "{}");
        assert_eq!(results_of(&run)[0].tool_call_id, "call_1");
    }

    #[test]
    fn a_call_the_gate_rejects_reaches_the_output_middleware_with_its_rewritten_arguments() {
        let script = Scripted::new(vec![tool_turn("call_1", "write"), text_turn("done")]);
        let mut config = config(script);
        let (rewrite, _) = rewriting(Some(r#"{"path":"b"}"#));
        config.rewrite_tool_args = rewrite;
        config.gate = Some(Refusing::new(&["write"]));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let middleware: OutputMiddleware = Arc::new(move |call: &ToolCall, _: &mut ToolResult| {
            record.lock().unwrap().push(call.arguments.clone());
        });
        config.tool_output_middleware = Some(middleware);
        let run = Run::start(Cancel::new(), config, prompts("go"));
        drain(&run);
        assert_eq!(result_text(&results_of(&run)[0]), REJECTED);
        assert_eq!(*seen.lock().unwrap(), vec![r#"{"path":"b"}"#]);
    }

    #[test]
    fn a_rewrite_that_returns_nothing_keeps_the_models_arguments() {
        let script = Scripted::new(vec![tool_turn("call_1", "read"), text_turn("done")]);
        let mut config = config(script);
        let (rewrite, asked) = rewriting(None);
        config.rewrite_tool_args = rewrite;
        let run = Run::start(Cancel::new(), config, prompts("go"));
        let events = answering(&run, "ran");
        assert_eq!(asked.lock().unwrap().len(), 1);
        assert_eq!(requested_arguments(&events), vec!["{}"]);
    }

    #[test]
    fn a_cut_off_call_is_refused_without_being_rewritten() {
        let script = Scripted::new(vec![
            calls_turn(StopReason::Length, &[call("call_1", "read")]),
            text_turn("done"),
        ]);
        let mut config = config(script);
        let (rewrite, asked) = rewriting(Some("{}"));
        config.rewrite_tool_args = rewrite;
        let run = Run::start(Cancel::new(), config, prompts("go"));
        drain(&run);
        assert!(asked.lock().unwrap().is_empty());
        assert!(results_of(&run)[0].is_error);
    }
}

mod raise_max_tokens_on_cut_off {
    use super::*;

    fn cut_off_turn(body: &str) -> Turn {
        Turn::Events(vec![StreamEvent::Done {
            message: message(StopReason::Length, body),
        }])
    }

    fn raising(script: Arc<Scripted>, raise: bool, requested: Option<u32>) -> Config {
        let mut config = config(script);
        config.model.max_tokens = 8000;
        config.options.max_tokens = requested;
        config.raise_max_tokens_on_cut_off = raise;
        config
    }

    fn caps(script: &Scripted) -> Vec<Option<u32>> {
        script
            .requests
            .lock()
            .unwrap()
            .iter()
            .map(|(_, cap)| *cap)
            .collect()
    }

    #[test]
    fn a_cut_off_answer_is_asked_to_continue_with_the_models_full_output_limit() {
        let script = Scripted::new(vec![cut_off_turn("partial"), text_turn("rest")]);
        let run = Run::start(
            Cancel::new(),
            raising(script.clone(), true, Some(1000)),
            prompts("go"),
        );
        drain(&run);
        assert_eq!(caps(&script), vec![Some(1000), Some(8000)]);
        let second = script.asked.lock().unwrap()[1].clone();
        assert_eq!(
            second.last().unwrap(),
            &Message::User(UserContent::Text(CONTINUE_REQUEST.to_string()))
        );
        assert_eq!(final_text(&run), "rest");
    }

    #[test]
    fn a_cut_off_answer_ends_the_run_unless_the_setting_can_raise_the_limit() {
        for (raise, requested) in [(false, Some(1000)), (true, Some(8000)), (true, None)] {
            let script = Scripted::new(vec![cut_off_turn("partial"), text_turn("rest")]);
            let run = Run::start(
                Cancel::new(),
                raising(script.clone(), raise, requested),
                prompts("go"),
            );
            drain(&run);
            assert_eq!(script.asked(), 1, "raise {raise} requested {requested:?}");
            assert_eq!(final_text(&run), "partial");
        }
    }

    #[test]
    fn a_cut_off_tool_call_raises_the_limit_for_the_next_turn_without_a_continue_request() {
        let script = Scripted::new(vec![
            calls_turn(StopReason::Length, &[call("call_1", "read")]),
            text_turn("done"),
        ]);
        let run = Run::start(
            Cancel::new(),
            raising(script.clone(), true, Some(1000)),
            prompts("go"),
        );
        drain(&run);
        assert_eq!(caps(&script), vec![Some(1000), Some(8000)]);
        let second = script.asked.lock().unwrap()[1].clone();
        assert!(matches!(second.last().unwrap(), Message::ToolResult(_)));
    }
}

mod retry_delay {
    use super::*;

    #[test]
    fn a_retry_waits_as_long_as_the_provider_asks() {
        let script = Scripted::new(vec![
            refusal("Rate limit exceeded. Please retry in 0.2s"),
            text_turn("recovered"),
        ]);
        let began = Instant::now();
        let run = Run::start(Cancel::new(), config(script.clone()), prompts("hi"));
        drain(&run);
        assert!(began.elapsed() >= Duration::from_millis(1200));
        assert_eq!(script.asked(), 2);
        assert_eq!(final_text(&run), "recovered");
    }

    #[test]
    fn the_wait_before_a_retry_never_exceeds_the_retry_delay_limit() {
        let script = Scripted::new(vec![
            refusal("Rate limit exceeded. Please retry in 30s"),
            refusal("Rate limit exceeded. Please retry in 30s"),
            text_turn("recovered"),
        ]);
        let mut config = config(script.clone());
        config.retry_delay = Duration::from_secs(10);
        config.max_retry_delay = Duration::from_millis(50);
        let began = Instant::now();
        let run = Run::start(Cancel::new(), config, prompts("hi"));
        drain(&run);
        assert!(began.elapsed() < Duration::from_secs(5));
        assert_eq!(script.asked(), 3);
        assert_eq!(final_text(&run), "recovered");
    }
}

mod compact_tool_output {
    use super::*;

    struct Seeing(Mutex<Vec<String>>);

    impl Gate for Seeing {
        fn approves(&self, call: &ToolCall) -> bool {
            self.0.lock().unwrap().push(call.arguments.clone());
            true
        }
    }

    fn tool(name: &str, parameters: serde_json::Value) -> Tool {
        Tool {
            name: name.to_string(),
            description: String::new(),
            parameters,
        }
    }

    fn compacting(script: Arc<Scripted>, compact: bool, to: &'static str) -> Config {
        let mut config = config(script);
        config.tools = vec![
            tool(
                "shell",
                json!({"type": "object", "properties": {"compact_output": {"type": "boolean"}}}),
            ),
            tool(
                "nested",
                json!({"type": "object", "properties": {"options": {"type": "object", "properties": {"compact_output": {"type": "boolean"}}}}}),
            ),
        ];
        config.compact_tool_output = compact;
        let rewrite: ArgsRewrite = Arc::new(move |_: &str, _: &str| Some(to.to_string()));
        config.rewrite_tool_args = Some(rewrite);
        config
    }

    fn requested(config: Config) -> Vec<String> {
        let run = Run::start(Cancel::new(), config, prompts("go"));
        answering(&run, "ran")
            .iter()
            .filter_map(|event| match event {
                Event::ToolCallRequested(call) => Some(call.arguments.clone()),
                _ => None,
            })
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_call_keeps_its_metadata_when_agent_compaction_is_enabled() {
        let workspace = tempfile::tempdir().unwrap();
        let mut registry = oxap_tools::registry::Registry::new();
        registry.register_defaults().unwrap();
        let shell = registry.resolve("Shell").unwrap();
        let mut config = config(Scripted::new(vec![
            tool_turn("call_1", "Shell"),
            text_turn("done"),
        ]));
        config.tools = vec![shell.to_tool()];
        config.compact_tool_output = true;
        let arguments = json!({
            "description": "Read a short result",
            "workspace_root": workspace.path().canonicalize().unwrap(),
            "command": "printf hello",
        })
        .to_string();
        config.rewrite_tool_args = Some(Arc::new(move |_, _| Some(arguments.clone())));
        let run = Run::start(Cancel::new(), config, prompts("go"));
        while let Ok(event) = run.events().recv_timeout(Duration::from_secs(5)) {
            match event {
                Event::ToolCallRequested(call) => {
                    let args: serde_json::Value = serde_json::from_str(&call.arguments).unwrap();
                    assert!(args.get("compact_output").is_none());
                    run.resolve_tool(&call.id, shell.run(&call)).unwrap();
                }
                Event::ToolCallResolved { result, .. } => {
                    assert_eq!(result.details.as_ref().unwrap()["raw_bytes"], 5);
                    assert!(result.artifacts.is_empty());
                    let results = results_of(&run);
                    assert_eq!(results, [result]);
                    return;
                }
                _ => {}
            }
        }
        panic!("Shell did not resolve");
    }

    #[test]
    fn the_configured_tools_reach_the_model_every_turn() {
        let script = Scripted::new(vec![tool_turn("call_1", "shell"), text_turn("done")]);
        let config = compacting(script.clone(), false, "{}");
        requested(config);
        let names = vec!["shell".to_string(), "nested".to_string()];
        assert_eq!(*script.tools.lock().unwrap(), vec![names.clone(), names]);
    }

    #[test]
    fn a_call_to_a_tool_taking_compact_output_runs_asking_for_it_after_the_gate_sees_the_args() {
        let script = Scripted::new(vec![tool_turn("call_1", "shell"), text_turn("done")]);
        let mut config = compacting(script, true, r#"{"command":"ls","b":1}"#);
        let gate = Arc::new(Seeing(Mutex::new(Vec::new())));
        config.gate = Some(gate.clone() as Arc<dyn Gate>);
        assert_eq!(
            requested(config),
            vec![r#"{"command":"ls","b":1,"compact_output":true}"#]
        );
        assert_eq!(*gate.0.lock().unwrap(), vec![r#"{"command":"ls","b":1}"#]);
    }

    #[test]
    fn an_empty_argument_object_is_asked_for_compact_output_alone() {
        let script = Scripted::new(vec![tool_turn("call_1", "shell"), text_turn("done")]);
        let config = compacting(script, true, "{}");
        assert_eq!(requested(config), vec![r#"{"compact_output":true}"#]);
    }

    #[test]
    fn arguments_nested_past_the_parsers_default_depth_are_still_asked_for_compact_output() {
        let nested = format!("{}1{}", "[".repeat(400), "]".repeat(400));
        let arguments: &'static str =
            Box::leak(format!(r#"{{"command":"ls","nested":{nested}}}"#).into_boxed_str());
        let script = Scripted::new(vec![tool_turn("call_1", "shell"), text_turn("done")]);
        let config = compacting(script, true, arguments);
        assert_eq!(
            requested(config),
            vec![format!(
                r#"{{"command":"ls","nested":{nested},"compact_output":true}}"#
            )]
        );
    }

    #[test]
    fn arguments_nested_deeper_than_the_loops_stack_could_recurse_are_asked_for_compact_output() {
        let nested = format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000));
        let arguments: &'static str =
            Box::leak(format!(r#"{{"nested":{nested}}}"#).into_boxed_str());
        let script = Scripted::new(vec![tool_turn("call_1", "shell"), text_turn("done")]);
        let config = compacting(script, true, arguments);
        assert_eq!(
            requested(config),
            vec![format!(r#"{{"nested":{nested},"compact_output":true}}"#)]
        );
    }

    #[test]
    fn a_compact_output_key_inside_a_nested_value_does_not_count_as_the_models_choice() {
        let script = Scripted::new(vec![tool_turn("call_1", "shell"), text_turn("done")]);
        let config = compacting(
            script,
            true,
            r#"{"options":{"verbose":true,"compact_output":false},"note":"\"compact_output\""}"#,
        );
        assert_eq!(
            requested(config),
            vec![
                r#"{"options":{"verbose":true,"compact_output":false},"note":"\"compact_output\"","compact_output":true}"#
            ]
        );
    }

    #[test]
    fn a_compact_output_the_model_chose_with_an_escaped_key_is_kept() {
        let script = Scripted::new(vec![tool_turn("call_1", "shell"), text_turn("done")]);
        let config = compacting(script, true, r#"{"compact\u005foutput":false}"#);
        assert_eq!(requested(config), vec![r#"{"compact\u005foutput":false}"#]);
    }

    #[test]
    fn a_compact_output_the_model_chose_is_kept() {
        let script = Scripted::new(vec![tool_turn("call_1", "shell"), text_turn("done")]);
        let config = compacting(script, true, r#"{"compact_output":false}"#);
        assert_eq!(requested(config), vec![r#"{"compact_output":false}"#]);
    }

    #[test]
    fn a_tool_naming_compact_output_only_below_its_root_is_run_as_asked() {
        let script = Scripted::new(vec![tool_turn("call_1", "nested"), text_turn("done")]);
        let config = compacting(script, true, r#"{"command":"ls"}"#);
        assert_eq!(requested(config), vec![r#"{"command":"ls"}"#]);
    }

    #[test]
    fn a_call_is_run_as_asked_unless_the_config_turns_compact_output_on() {
        let script = Scripted::new(vec![tool_turn("call_1", "shell"), text_turn("done")]);
        let config = compacting(script, false, r#"{"command":"ls"}"#);
        assert_eq!(requested(config), vec![r#"{"command":"ls"}"#]);
    }

    #[test]
    fn a_call_the_gate_rejects_reaches_the_output_middleware_asking_for_compact_output() {
        let script = Scripted::new(vec![tool_turn("call_1", "shell"), text_turn("done")]);
        let mut config = compacting(script, true, "{}");
        config.gate = Some(Refusing::new(&["shell"]));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let middleware: OutputMiddleware = Arc::new(move |call: &ToolCall, _: &mut ToolResult| {
            record.lock().unwrap().push(call.arguments.clone());
        });
        config.tool_output_middleware = Some(middleware);
        let run = Run::start(Cancel::new(), config, prompts("go"));
        drain(&run);
        assert_eq!(result_text(&results_of(&run)[0]), REJECTED);
        assert_eq!(*seen.lock().unwrap(), vec![r#"{"compact_output":true}"#]);
    }
}

mod request_settings {
    use super::*;

    fn sent(script: &Scripted) -> Vec<Sent> {
        script.sent.lock().unwrap().clone()
    }

    #[test]
    fn the_key_session_budgets_and_retry_limit_reach_every_turn() {
        let script = Scripted::new(vec![tool_turn("call_1", "read"), text_turn("done")]);
        let mut config = config(script.clone());
        let budgets = ThinkingBudgets {
            low: Some(1024),
            high: Some(8192),
            ..ThinkingBudgets::default()
        };
        config.api_key = Some("fixed-key".to_string());
        config.session_id = Some("session-1".to_string());
        config.thinking_budgets = Some(budgets);
        config.max_retry_delay = Duration::from_secs(5);
        let run = Run::start(Cancel::new(), config, prompts("go"));
        answering(&run, "ran");
        let turn = (
            Some("fixed-key".to_string()),
            Some("session-1".to_string()),
            Some(budgets),
            Duration::from_secs(5),
        );
        assert_eq!(sent(&script), vec![turn.clone(), turn]);
    }

    #[test]
    fn an_unset_retry_limit_is_sent_as_sixty_seconds() {
        let script = Scripted::new(vec![text_turn("done")]);
        let run = Run::start(Cancel::new(), config(script.clone()), prompts("go"));
        drain(&run);
        assert_eq!(
            sent(&script),
            vec![(None, None, None, Duration::from_secs(60))]
        );
    }

    #[test]
    fn a_key_source_answers_for_each_turns_provider_before_the_fixed_key() {
        let script = Scripted::new(vec![tool_turn("call_1", "read"), text_turn("done")]);
        let mut config = config(script.clone());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let record = asked.clone();
        let source: ApiKey = Arc::new(move |provider: &str| {
            record.lock().unwrap().push(provider.to_string());
            (provider == "local").then(|| "local-key".to_string())
        });
        let other = Model {
            id: "other-model".to_string(),
            provider: "other".to_string(),
            ..Model::default()
        };
        let next = Mutex::new(Some(other));
        config.api_key = Some("fixed-key".to_string());
        config.get_api_key = Some(source);
        config.next_model = Some(Arc::new(move || next.lock().unwrap().take()));
        let run = Run::start(Cancel::new(), config, prompts("go"));
        answering(&run, "ran");
        let keys: Vec<Option<String>> = sent(&script).into_iter().map(|turn| turn.0).collect();
        assert_eq!(
            keys,
            vec![Some("local-key".to_string()), Some("fixed-key".to_string())]
        );
        assert_eq!(*asked.lock().unwrap(), vec!["local", "other"]);
    }
}
