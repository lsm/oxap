use crossbeam_channel::{unbounded, Receiver};
use oxap_agent::{Cancel, Config, Event, Run, Streamer, Termination, TurnRequest};
use oxap_provider::{
    AssistantBlock, AssistantMessage, ContentPart, Event as StreamEvent, Message, Model,
    StopReason, StreamOptions, TextPart, Usage, UserContent,
};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone)]
enum Turn {
    Events(Vec<StreamEvent>),
    HoldAfterDelta(String),
}

#[derive(Default)]
struct Scripted {
    turns: Mutex<Vec<Turn>>,
    asked: Mutex<Vec<Vec<Message>>>,
}

impl Scripted {
    fn new(turns: Vec<Turn>) -> Arc<Scripted> {
        Arc::new(Scripted {
            turns: Mutex::new(turns),
            asked: Mutex::new(Vec::new()),
        })
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

impl Streamer for Scripted {
    fn stream(&self, request: TurnRequest, done: Receiver<()>) -> Receiver<StreamEvent> {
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
        streamer,
        options: StreamOptions::default(),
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
        "message_start message_end agent_start turn_start text_delta turn_end agent_end"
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
