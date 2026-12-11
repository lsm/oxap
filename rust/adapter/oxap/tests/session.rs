#![cfg(unix)]

#[path = "session/compact.rs"]
mod compact;
#[path = "session/compaction.rs"]
mod compaction;
#[path = "session/input.rs"]
mod input;
#[path = "session/jobs.rs"]
mod jobs;
#[path = "session/mcp.rs"]
mod mcp;
#[path = "session/models.rs"]
mod models;
#[path = "session/provided.rs"]
mod provided;
#[path = "session/reopen.rs"]
mod reopen;
#[path = "session/saved.rs"]
mod saved;
#[path = "session/settings.rs"]
mod settings;
#[path = "session/shell.rs"]
mod shell;
#[path = "session/steer.rs"]
mod steer;
mod support;
#[path = "session/tool_choice.rs"]
mod tool_choice;
#[path = "session/transcript.rs"]
mod transcript;
#[path = "session/turns.rs"]
mod turns;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{bounded, unbounded, Receiver, Sender};
use futures::executor::block_on;
use oxap_adapter::testkit::{drain, next, RunTrace};
use oxap_adapter::{
    Adapter as _, Error, EventStream, InteractionResolution, OpenRequest, Recovery, ReplayGap,
    ResumeRequest, Session, SubmitRequest,
};
use oxap_adapter_oxap::{Adapter, PermissionMode};
use oxap_agent::{Config, Gate, ProviderStreamer, Streamer, TurnRequest, REJECTED};
use oxap_inference_serve::Runner;
use oxap_protocol::{
    Admission, EffectiveDeliveryMode, Envelope, Message, MessageContent, MessageRole,
    MessageSubmitRequest, MessageSubmitResponse, Participant, PermissionResolveRequest,
    RequestedDeliveryMode, RunId, RunStatus, SessionStatus, ToolDefinition,
};
use oxap_provider::{
    ContentPart, Event, Message as LoopMessage, StopReason, ToolCall, ToolResult, UserContent,
};
use oxap_provider_catalog::{Catalog, Endpoint, EnvironmentValue, Provider};
use serde_json::{json, Value};
use support::*;

const WAIT: Duration = Duration::from_secs(10);

struct Recording {
    script: Arc<dyn Streamer>,
    asked: Sender<Vec<LoopMessage>>,
}

struct Prompted(Sender<Option<String>>);

impl Streamer for Prompted {
    fn stream(&self, request: TurnRequest, _: Receiver<()>) -> Receiver<Event> {
        self.0.send(request.system_prompt).unwrap();
        let (out, events) = unbounded();
        out.send(done(StopReason::Stop, "ok")).unwrap();
        events
    }
}

impl Streamer for Recording {
    fn stream(&self, request: TurnRequest, done: Receiver<()>) -> Receiver<Event> {
        self.asked.send(request.messages.clone()).unwrap();
        self.script.stream(request, done)
    }
}

fn recorded(turns: Vec<Turn>) -> (Config, Receiver<Vec<LoopMessage>>) {
    let (asked, heard) = unbounded();
    let mut config = config(turns);
    config.streamer = Arc::new(Recording {
        script: config.streamer,
        asked,
    });
    (config, heard)
}

fn said(messages: &[LoopMessage]) -> Vec<String> {
    let text = |parts: &[ContentPart]| match parts.first() {
        Some(ContentPart::Text(part)) => part.text.clone(),
        Some(ContentPart::ToolCall(call)) => format!("call {}", call.name),
        other => panic!("unexpected part {other:?}"),
    };
    let said = messages.iter().map(|message| match message {
        LoopMessage::User(UserContent::Text(prompt)) => format!("user: {prompt}"),
        LoopMessage::Assistant(reply) => format!("assistant: {}", text(&reply.parts)),
        LoopMessage::ToolResult(result) => format!("tool: {}", text(&result.parts)),
        other => panic!("unexpected message {other:?}"),
    });
    said.collect()
}

fn adapter(config: Config) -> Adapter {
    Adapter::new(config, |call, _| ToolResult {
        parts: vec![text_part(&format!("{} ran", call.name))],
        ..ToolResult::default()
    })
}

fn opening() -> OpenRequest {
    OpenRequest {
        session_id: "session-1".into(),
        participant: Participant {
            id: "client".into(),
            ..Participant::default()
        },
        ..OpenRequest::default()
    }
}

fn open(adapter: &Adapter) -> Box<dyn Session> {
    block_on(adapter.open(opening())).expect("the session opens")
}

fn prompt(text: &str) -> MessageSubmitRequest {
    MessageSubmitRequest {
        session_id: "session-1".into(),
        messages: vec![Message {
            role: MessageRole::USER,
            content: MessageContent::from_text(text),
            ..Message::default()
        }],
        delivery: RequestedDeliveryMode::AUTO,
        ..MessageSubmitRequest::default()
    }
}

fn submit(
    session: &dyn Session,
    request: MessageSubmitRequest,
    id: &str,
) -> Result<(MessageSubmitResponse, EventStream), Error> {
    block_on(session.submit(SubmitRequest {
        request,
        envelope_id: id.into(),
    }))
}

fn valid(adapter: &Adapter, admission: MessageSubmitResponse, events: Vec<Envelope>) {
    let plain = MessageSubmitRequest {
        delivery: admission.requested_delivery.clone(),
        ..prompt("hi")
    };
    valid_as(adapter, plain, admission, events);
}

fn valid_as(
    adapter: &Adapter,
    submitted: MessageSubmitRequest,
    admission: MessageSubmitResponse,
    events: Vec<Envelope>,
) {
    trace(adapter, submitted, admission, events).assert_valid();
}

fn trace(
    adapter: &Adapter,
    submitted: MessageSubmitRequest,
    admission: MessageSubmitResponse,
    events: Vec<Envelope>,
) -> RunTrace {
    let descriptor = block_on(adapter.probe()).unwrap();
    RunTrace {
        cancelled: kinds(&events).last() == Some(&"run.cancelled"),
        opened: Some(opening()),
        submitted: Some(submitted),
        ..RunTrace::new(admission, descriptor, events)
    }
}

fn payload(event: &Envelope) -> Value {
    serde_json::from_str(event.payload.as_ref().unwrap().get()).unwrap()
}

fn run(adapter: &Adapter, session: &dyn Session, text: &str, id: &str) -> Vec<Envelope> {
    let (admission, mut stream) = submit(session, prompt(text), id).expect("the run starts");
    let events = drain(&mut stream, WAIT);
    valid(adapter, admission, events.clone());
    events
}

fn waiting_tool(config: Config) -> (Adapter, Sender<()>) {
    let (release, released) = bounded(0);
    let adapter = Adapter::new(config, move |_, _| {
        released.recv_timeout(WAIT).unwrap();
        ToolResult {
            parts: vec![text_part("ran")],
            ..ToolResult::default()
        }
    });
    (adapter, release)
}

fn replay(
    session: &dyn Session,
    run: Option<&RunId>,
    after_sequence: u64,
) -> Result<(Recovery, EventStream), Error> {
    block_on(session.resume(ResumeRequest {
        run_id: run.unwrap().clone(),
        after_sequence,
    }))
}

fn ids(events: &[Envelope]) -> Vec<&str> {
    events.iter().map(|event| event.id.as_str()).collect()
}

fn kinds(events: &[Envelope]) -> Vec<&str> {
    let kinds = events.iter().map(|event| event.envelope_type.as_str());
    kinds.collect()
}

fn refused_feature(error: Error) -> String {
    match error {
        Error::UnsupportedControl(control) => control.feature,
        other => panic!("{other}, want an unsupported control"),
    }
}

fn provider(replies: &'static [&'static str]) -> (String, Receiver<(String, Value)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (sender, seen) = unbounded();
    thread::spawn(move || {
        for reply in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut head, mut line) = (String::new(), String::new());
            while reader.read_line(&mut line).unwrap() > 2 {
                head.push_str(&line.to_ascii_lowercase());
                line.clear();
            }
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .expect("a request with a body");
            let mut body = vec![0; length.parse().unwrap()];
            reader.read_exact(&mut body).unwrap();
            sender
                .send((head, serde_json::from_slice(&body).unwrap()))
                .unwrap();
            let delta = json!({"choices": [{"delta": {"content": reply}}]});
            let stop = json!({"choices": [{"delta": {}, "finish_reason": "stop"}],
                              "usage": {"prompt_tokens": 5, "completion_tokens": 2}});
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n\
                 data: {delta}\n\ndata: {stop}\n\ndata: [DONE]\n\n"
            )
            .unwrap();
        }
    });
    (base, seen)
}

fn over_http(base: String) -> Config {
    let wire = "openai-completions".to_owned();
    let runner = Arc::new(Runner {
        catalog: Catalog {
            providers: vec![Provider {
                id: "local".into(),
                auth: vec!["api_key".into()],
                credential_env: vec!["LOCAL_API_KEY".into()],
                wires: vec![wire.clone()],
                endpoints: vec![Endpoint {
                    wire,
                    session_header: "x-session".into(),
                    ..Endpoint::default()
                }],
                ..Provider::default()
            }],
        },
        environment: vec![EnvironmentValue::new("LOCAL_API_KEY", "sk-oxap-test")],
        ..Runner::default()
    });
    let mut config = config(Vec::new());
    config.streamer = Arc::new(ProviderStreamer::new(move || runner.clone()));
    config.model.id = "org/m 1".into();
    config.model.base_url = Some(base);
    config.model.max_tokens = 8192;
    config
}

#[test]
fn a_session_answers_two_turns_over_a_loopback_provider_and_remembers_the_first() {
    const MODEL_REF: &str = "local/openai-completions@org%2Fm%201";
    let (base, seen) = provider(&["hello", "again"]);
    let adapter = adapter(over_http(base));
    let session = open(&adapter);
    let idle = block_on(session.state()).unwrap();
    assert_eq!(idle.status, SessionStatus::IDLE);
    assert_eq!(idle.current_model_id, MODEL_REF);

    let first = run(&adapter, session.as_ref(), "hi", "submit-1");
    let kinds: Vec<&str> = first
        .iter()
        .map(|event| event.envelope_type.as_str())
        .collect();
    assert_eq!(
        kinds,
        [
            "run.started",
            "content.delta",
            "content.completed",
            "run.completed"
        ]
    );
    let completed = payload(&first[3]);
    assert_eq!(completed["final_response"]["content"], "hello");
    assert_eq!(completed["model_id"], MODEL_REF);
    assert_eq!(completed["usage"]["total_tokens"], 7);
    let (head, body) = seen.recv_timeout(WAIT).unwrap();
    assert!(head.contains("x-session: session-1\r\n"), "{head}");
    assert_eq!(body["model"], "org/m 1");

    run(&adapter, session.as_ref(), "more", "submit-2");
    let (_, body) = seen.recv_timeout(WAIT).unwrap();
    let roles: Vec<&Value> = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| &message["role"])
        .collect();
    assert_eq!(roles, ["user", "assistant", "user"]);
    assert!(body["messages"][1].to_string().contains("hello"));

    let state = block_on(session.state()).unwrap();
    assert_eq!(state.status, SessionStatus::IDLE);
    assert!(state.active_runs.is_empty() && state.active_run_id.is_none());
    let as_of = serde_json::to_value(state.as_of).unwrap();
    assert_eq!(
        as_of["admitted_submit_requests"],
        json!(["submit-1", "submit-2"])
    );
    let runs = [&as_of["settled"][0], &as_of["settled"][1]];
    assert_eq!(runs.map(|run| &run["sequence"]), [4, 4]);
    assert_ne!(runs[0]["run_id"], runs[1]["run_id"]);
}

#[test]
fn a_tool_call_runs_in_the_host_and_its_result_reaches_the_model() {
    let (config, heard) = recorded(vec![calls("{}"), answers("done")]);
    let adapter = adapter(config);
    let events = run(&adapter, open(&adapter).as_ref(), "read it", "submit-1");
    let completed = events
        .iter()
        .find(|event| event.envelope_type.as_str() == "action.call.completed");
    assert!(
        completed.is_some(),
        "the call completes before the run ends"
    );
    assert_eq!(payload(events.last().unwrap())["stop_reason"], "end_turn");
    assert_eq!(heard.len(), 2);
    assert_eq!(
        said(&heard.iter().take(2).last().unwrap()),
        ["user: read it", "assistant: call Read", "tool: Read ran"]
    );
}

#[test]
fn a_running_session_refuses_a_close_and_fails_its_runs_when_dropped() {
    let adapter = adapter(config(vec![Turn::Hold(vec![says("hel")])]));
    let session = open(&adapter);
    let (admission, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    let mut events = vec![next(&mut stream, WAIT), next(&mut stream, WAIT)];

    let state = block_on(session.state()).unwrap();
    assert_eq!(state.status, SessionStatus::RUNNING);
    assert_eq!(state.current_model_id, MODEL);
    assert_eq!(state.active_run_id, admission.run_id);
    assert_eq!(
        serde_json::to_value(&state.active_runs).unwrap(),
        json!([{
            "run_id": admission.run_id,
            "status": "running",
            "relationship": "primary",
            "as_of_sequence": 2,
            "admitted_submit_requests": ["submit-1"],
        }])
    );
    let (waiting, mut unstarted) =
        submit(session.as_ref(), prompt("and"), "submit-2").expect("the run is queued");
    assert_eq!(block_on(session.close()), Err(Error::RunActive));

    drop(session);
    events.extend(drain(&mut stream, WAIT));
    let failed = events.last().unwrap();
    assert_eq!(failed.envelope_type.as_str(), "run.failed");
    assert_eq!(
        payload(failed)["error"]["message"],
        "the session was dropped while the run was active"
    );
    valid(&adapter, admission, events);

    let events = drain(&mut unstarted, WAIT);
    assert_eq!(events.len(), 1, "a run that never started only fails");
    assert_eq!(events[0].envelope_type.as_str(), "run.failed");
    valid(&adapter, waiting, events);
}

#[test]
fn a_busy_session_queues_eight_runs_and_runs_them_in_order() {
    let mut turns = vec![calls("{}"), answers("reply 0")];
    turns.extend((1..=8).map(|index| answers(&format!("reply {index}"))));
    let (config, heard) = recorded(turns);
    let (adapter, release) = waiting_tool(config);
    let session = open(&adapter);
    let ask = |index: usize| {
        let (text, id) = (format!("ask {index}"), format!("submit-{index}"));
        submit(session.as_ref(), prompt(&text), &id)
    };
    let mut runs: Vec<_> = (0..=8).map(|index| ask(index).unwrap()).collect();
    assert_eq!(runs[0].0.admission, Admission::STARTED);
    for (admission, _) in &runs[1..] {
        assert_eq!(admission.admission, Admission::QUEUED);
        assert_eq!(admission.status, RunStatus::QUEUED);
        assert_eq!(admission.effective_delivery, EffectiveDeliveryMode::QUEUE);
        assert_eq!(admission.delivery_resolution, "session_busy");
    }
    assert_eq!(ask(9).err(), Some(Error::RunActive));

    let state = block_on(session.state()).unwrap();
    assert_eq!(state.status, SessionStatus::RUNNING);
    assert_eq!(state.active_run_id, runs[0].0.run_id);
    let positions: Vec<_> = state
        .active_runs
        .iter()
        .map(|run| run.queue_position)
        .collect();
    let places = std::iter::once(None).chain((1..=8).map(Some));
    assert_eq!(positions, places.collect::<Vec<_>>());
    let last = state.active_runs.last().unwrap();
    assert_eq!(Some(&last.run_id), runs[8].0.run_id.as_ref());
    assert_eq!(last.status, RunStatus::QUEUED);
    assert_eq!(last.as_of_sequence, Some(0));
    assert_eq!(state.as_of.unwrap().admitted_submit_requests.len(), 9);

    release.send_timeout((), WAIT).unwrap();
    for (index, (admission, stream)) in runs.iter_mut().enumerate() {
        let events = drain(stream, WAIT);
        assert_eq!(events[0].envelope_type.as_str(), "run.started");
        assert_eq!(
            payload(events.last().unwrap())["final_response"]["content"],
            format!("reply {index}")
        );
        valid(&adapter, admission.clone(), events);
    }
    let mut spoken = vec![
        "user: ask 0".to_owned(),
        "assistant: call Read".into(),
        "tool: ran".into(),
    ];
    for index in 1..=8 {
        spoken.push(format!("assistant: reply {}", index - 1));
        spoken.push(format!("user: ask {index}"));
    }
    assert_eq!(said(&heard.try_iter().last().unwrap()), spoken);
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.status, SessionStatus::IDLE);
    assert_eq!(state.as_of.unwrap().settled.len(), 9);
    assert_eq!(block_on(session.close()), Ok(()));
}

#[test]
fn an_explicit_queue_on_an_idle_session_is_a_reservation_that_then_runs() {
    let adapter = adapter(config(vec![answers("done")]));
    let session = open(&adapter);
    let request = MessageSubmitRequest {
        delivery: RequestedDeliveryMode::QUEUE,
        ..prompt("hi")
    };
    let (admission, mut stream) = submit(session.as_ref(), request, "submit-1").unwrap();
    assert_eq!(admission.admission, Admission::QUEUED);
    assert_eq!(admission.delivery_resolution, "session_idle");
    let events = drain(&mut stream, WAIT);
    assert_eq!(
        events.last().unwrap().envelope_type.as_str(),
        "run.completed"
    );
    valid(&adapter, admission, events);
}

#[test]
fn a_request_submitted_twice_is_listed_once_in_the_state() {
    let adapter = adapter(config(vec![answers("one"), answers("two")]));
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "hi", "submit-1");
    run(&adapter, session.as_ref(), "hi", "submit-1");
    let as_of = block_on(session.state()).unwrap().as_of.unwrap();
    assert_eq!(as_of.admitted_submit_requests, ["submit-1".into()]);
    assert_eq!(as_of.settled.len(), 2);
}

#[test]
fn a_replay_repeats_a_runs_events_after_the_cursor_and_follows_one_still_running() {
    let (adapter, release) = waiting_tool(config(vec![calls("{}"), answers("done")]));
    let session = open(&adapter);
    let (admission, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    let run = admission.run_id.as_ref();
    let mut events: Vec<_> = (0..4).map(|_| next(&mut stream, WAIT)).collect();

    let (recovery, mut live) = replay(session.as_ref(), run, 2).unwrap();
    assert_eq!(recovery.state.status, SessionStatus::RUNNING);
    assert_eq!((recovery.replayed_from, recovery.replayed_through), (3, 4));
    release.send_timeout((), WAIT).unwrap();
    events.extend(drain(&mut stream, WAIT));
    assert_eq!(ids(&drain(&mut live, WAIT)), ids(&events)[2..]);

    let latest = events.len() as u64;
    let (_, mut whole) = replay(session.as_ref(), run, 0).unwrap();
    assert_eq!(ids(&drain(&mut whole, WAIT)), ids(&events));
    let (recovery, mut nothing) = replay(session.as_ref(), run, latest).unwrap();
    assert_eq!(recovery.replayed_through, latest);
    assert!(drain(&mut nothing, WAIT).is_empty());

    let refusal = |run: &RunId, after| replay(session.as_ref(), Some(run), after).err();
    assert_eq!(
        refusal(run.unwrap(), latest + 1),
        Some(Error::ReplayCursorFuture)
    );
    assert_eq!(
        refusal(&"run-elsewhere".into(), 0),
        Some(Error::RunNotFound)
    );
    block_on(session.close()).unwrap();
    assert_eq!(refusal(run.unwrap(), 0), Some(Error::SessionClosed));
}

#[test]
fn a_replay_from_events_the_session_no_longer_keeps_is_refused_as_a_gap() {
    const KEPT: u64 = 1 << 16;
    let mut reply: Vec<_> = (0..KEPT).map(|_| says("a")).collect();
    reply.push(done(StopReason::Stop, "a"));
    let adapter = adapter(config(vec![Turn::Reply(reply)]));
    let session = open(&adapter);
    let (admission, mut stream) = submit(session.as_ref(), prompt("go on"), "submit-1").unwrap();
    let latest = KEPT + 3;
    assert_eq!(drain(&mut stream, WAIT).len() as u64, latest);
    let run = admission.run_id.as_ref();
    let gap = ReplayGap {
        requested_after: 2,
        oldest_available: 4,
        latest_available: latest,
    };
    assert_eq!(
        replay(session.as_ref(), run, 2).err(),
        Some(Error::ReplayGap(gap))
    );
    let (recovery, _) = replay(session.as_ref(), run, 3).unwrap();
    assert_eq!(
        (recovery.replayed_from, recovery.replayed_through),
        (4, latest)
    );
}

#[test]
fn the_model_is_told_the_workspace_an_open_names_or_else_the_adapters_own() {
    let (prompted, prompts) = unbounded();
    let prompt_for = |own: &str, instructions: Option<&str>, metadata: Value| {
        let config = Config {
            streamer: Arc::new(Prompted(prompted.clone())),
            system_prompt: instructions.map(str::to_owned),
            ..config(Vec::new())
        };
        let adapter = adapter(config).with_workspace_root(own);
        let request = OpenRequest {
            metadata: metadata.as_object().unwrap().clone(),
            ..opening()
        };
        let session = block_on(adapter.open(request)).unwrap();
        run(&adapter, session.as_ref(), "hi", "submit-1");
        prompts.recv_timeout(WAIT).unwrap()
    };
    let named = json!({"oxap": {"workspace_root": "/work"}});
    let told = prompt_for("/base", None, named.clone()).unwrap();
    assert!(
        told.starts_with("Default workspace root: /work\n"),
        "{told}"
    );
    assert!(told.contains("`workspace_root`"), "{told}");
    for other in [json!({}), json!({"oxap": {"workspace_root": ""}})] {
        let told = prompt_for("/base", None, other).unwrap();
        assert!(
            told.starts_with("Default workspace root: /base\n"),
            "{told}"
        );
    }
    let told = prompt_for("", Some("Be brief."), named).unwrap();
    assert!(
        told.starts_with("Be brief.\n\nDefault workspace root: /work\n"),
        "{told}"
    );
    assert_eq!(prompt_for("", None, json!({})), None);
}

#[test]
fn a_failed_run_leaves_the_session_open_and_keeps_the_work_it_did() {
    let cut_off = Turn::Reply(vec![says("par")]);
    let (config, heard) = recorded(vec![calls("{}"), cut_off, answers("done")]);
    let adapter = adapter(config);
    let session = open(&adapter);
    let events = run(&adapter, session.as_ref(), "read it", "submit-1");
    assert_eq!(events.last().unwrap().envelope_type.as_str(), "run.failed");
    let events = run(&adapter, session.as_ref(), "go on", "submit-2");
    assert_eq!(
        events.last().unwrap().envelope_type.as_str(),
        "run.completed"
    );
    let last = said(&heard.try_iter().last().unwrap());
    assert_eq!(
        last[..3],
        ["user: read it", "assistant: call Read", "tool: Read ran"]
    );
    assert_eq!(last.last().unwrap(), "user: go on");
}

#[test]
fn a_session_refuses_what_it_does_not_offer_and_every_submit_once_closed() {
    let adapter = adapter(config(Vec::new()));
    let session = open(&adapter);
    let refusal = |request| submit(session.as_ref(), request, "submit-1").err().unwrap();
    let aside = MessageSubmitRequest {
        delivery: RequestedDeliveryMode::BTW,
        ..prompt("hi")
    };
    assert_eq!(
        refused_feature(refusal(aside)),
        "session.message.delivery.btw"
    );
    let elsewhere = MessageSubmitRequest {
        session_id: "session-2".into(),
        ..prompt("hi")
    };
    assert_eq!(refusal(elsewhere), Error::RunNotFound);
    let silent = MessageSubmitRequest {
        messages: Vec::new(),
        ..prompt("")
    };
    assert_eq!(refusal(silent), Error::InvalidSubmission);
    assert!(matches!(
        refusal(prompt("")),
        Error::InvalidSubmissionDetail(_)
    ));

    assert_eq!(block_on(session.close()), Ok(()));
    assert_eq!(refusal(prompt("hi")), Error::SessionClosed);
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.status, SessionStatus::CLOSED);
}

#[test]
fn an_open_is_refused_without_a_participant_or_with_a_reopen_it_does_not_offer() {
    let adapter = adapter(config(Vec::new()));
    let refusal = |request| block_on(adapter.open(request)).err().unwrap();
    let nobody = OpenRequest {
        participant: Participant::default(),
        ..opening()
    };
    assert_eq!(refusal(nobody), Error::InvalidParticipant);
    let reopen = OpenRequest {
        reopen: true,
        ..opening()
    };
    assert_eq!(refused_feature(refusal(reopen)), "session.open.reopen");
}

#[test]
fn a_loop_that_panics_fails_its_run_and_leaves_the_session_closable() {
    let adapter = adapter(config(vec![calls("{}")]));
    let session = open(&adapter);
    let events = run(&adapter, session.as_ref(), "read it", "submit-1");
    let failed = events.last().unwrap();
    assert_eq!(failed.envelope_type.as_str(), "run.failed");
    assert_eq!(
        payload(failed)["error"]["message"],
        "the agent loop stopped without ending the run"
    );
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.status, SessionStatus::IDLE);
    assert_eq!(block_on(session.close()), Ok(()));
}

#[test]
fn a_tool_that_panics_is_a_failed_call_and_the_run_goes_on() {
    let (config, heard) = recorded(vec![calls("{}"), answers("done")]);
    let adapter = Adapter::new(config, |_, _| panic!("a broken tool"));
    let events = run(&adapter, open(&adapter).as_ref(), "read it", "submit-1");
    let failed = events
        .iter()
        .find(|event| event.envelope_type.as_str() == "action.call.failed")
        .expect("the call fails");
    let reason = "the tool \"Read\" panicked";
    assert_eq!(payload(failed)["error"]["message"], reason);
    assert_eq!(
        events.last().unwrap().envelope_type.as_str(),
        "run.completed"
    );
    let last = said(&heard.try_iter().last().unwrap());
    assert_eq!(last.last().unwrap(), &format!("tool: {reason}"));
}

fn until(stream: &mut EventStream, kind: &str) -> Vec<Envelope> {
    let mut events = vec![next(stream, WAIT)];
    while kinds(&events).last() != Some(&kind) {
        events.push(next(stream, WAIT));
    }
    events
}

fn cancel(session: &dyn Session, run: Option<&RunId>) -> Result<RunStatus, Error> {
    let response = block_on(session.cancel(run.unwrap().clone()))?;
    assert!(response.accepted);
    Ok(response.status)
}

#[test]
fn cancelling_a_run_settles_it_cancelled_and_leaves_the_session_open() {
    let mut reply: Vec<_> = (0..1000).map(|_| says("a")).collect();
    reply.insert(0, says("hel"));
    let (config, heard) = recorded(vec![Turn::Hold(reply), answers("ok")]);
    let adapter = adapter(config);
    let session = open(&adapter);
    let (admission, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    let run_id = admission.run_id.clone();
    let mut events = until(&mut stream, "content.delta");
    let first = cancel(session.as_ref(), run_id.as_ref());
    assert_eq!(first, Ok(RunStatus::CANCELLING));
    events.extend(drain(&mut stream, WAIT));
    let told: Vec<_> = kinds(&events)
        .into_iter()
        .filter(|kind| *kind != "content.delta")
        .collect();
    assert_eq!(told, ["run.started", "run.status.updated", "run.cancelled"]);
    valid(&adapter, admission, events);
    let again = cancel(session.as_ref(), run_id.as_ref());
    assert_eq!(again, Ok(RunStatus::CANCELLED));
    let elsewhere = cancel(session.as_ref(), Some(&"run-elsewhere".into()));
    assert_eq!(elsewhere, Err(Error::RunNotFound));

    let events = run(&adapter, session.as_ref(), "more", "submit-2");
    assert_eq!(kinds(&events).last(), Some(&"run.completed"));
    assert_eq!(
        said(&heard.try_iter().last().unwrap()),
        ["user: hi", "assistant: the run was cancelled", "user: more"]
    );
    let finished = cancel(session.as_ref(), events[0].run_id.as_ref());
    assert!(matches!(finished, Err(Error::RunAlreadyTerminal { .. })));
    block_on(session.close()).unwrap();
    let closed = cancel(session.as_ref(), run_id.as_ref());
    assert_eq!(closed, Err(Error::SessionClosed));
}

#[test]
fn cancelling_a_queued_run_ends_it_alone_and_the_rest_still_run() {
    let turns = vec![calls("{}"), answers("one"), answers("three")];
    let (adapter, release) = waiting_tool(config(turns));
    let session = open(&adapter);
    let ask = |id: &str| submit(session.as_ref(), prompt(id), id).unwrap();
    let mut runs = [ask("submit-1"), ask("submit-2"), ask("submit-3")];
    let queued = cancel(session.as_ref(), runs[1].0.run_id.as_ref());
    assert_eq!(queued, Ok(RunStatus::CANCELLING));
    assert_eq!(block_on(session.state()).unwrap().active_runs.len(), 2);
    release.send_timeout((), WAIT).unwrap();
    let ends = ["run.completed", "run.cancelled", "run.completed"];
    for ((admission, stream), end) in runs.iter_mut().zip(ends) {
        let events = drain(stream, WAIT);
        assert_eq!(kinds(&events).last(), Some(&end));
        if end == "run.cancelled" {
            assert_eq!(events.len(), 1, "a run that never started only ends");
        }
        valid(&adapter, admission.clone(), events);
    }
}

#[test]
fn a_run_cancelled_before_its_worker_starts_never_lets_two_runs_overlap() {
    for _ in 0..50 {
        let (config, heard) = recorded((0..3).map(|_| answers("ok")).collect());
        let adapter = adapter(config);
        let session = open(&adapter);
        let reserved = MessageSubmitRequest {
            delivery: RequestedDeliveryMode::QUEUE,
            ..prompt("reserved")
        };
        let (admission, _) = submit(session.as_ref(), reserved, "submit-1").unwrap();
        let _ended_first = cancel(session.as_ref(), admission.run_id.as_ref());
        let (_, mut second) = submit(session.as_ref(), prompt("b"), "submit-2").unwrap();
        let (_, mut third) = submit(session.as_ref(), prompt("c"), "submit-3").unwrap();
        drain(&mut second, WAIT);
        drain(&mut third, WAIT);
        let last = said(&heard.try_iter().last().unwrap());
        assert_eq!(
            last[last.len() - 3..],
            ["user: b", "assistant: ok", "user: c"]
        );
    }
}

#[test]
fn cancelling_a_run_ends_its_open_call_and_signals_the_tool() {
    let (entered, running) = bounded(1);
    let (seen, signalled) = bounded(1);
    let (config, heard) = recorded(vec![calls("{}"), answers("ok")]);
    let adapter = Adapter::new(config, move |_, cancel| {
        entered.send(()).unwrap();
        let _closed_by_cancel = cancel.done().recv_timeout(WAIT);
        seen.send(cancel.is_cancelled()).unwrap();
        ToolResult::default()
    });
    let session = open(&adapter);
    let (admission, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    let mut events = until(&mut stream, "action.call.started");
    assert_eq!(running.recv_timeout(WAIT), Ok(()));
    cancel(session.as_ref(), admission.run_id.as_ref()).unwrap();
    assert_eq!(signalled.recv_timeout(WAIT), Ok(true));
    events.extend(drain(&mut stream, WAIT));
    assert_eq!(
        kinds(&events)[4..],
        [
            "run.status.updated",
            "action.call.cancelled",
            "run.cancelled"
        ]
    );
    valid(&adapter, admission, events);

    run(&adapter, session.as_ref(), "more", "submit-2");
    let last = said(&heard.try_iter().last().unwrap());
    assert_eq!(last[..2], ["user: hi", "assistant: call Read"]);
    assert!(last[2].contains("cancelled"), "{}", last[2]);
    assert_eq!(last[3..], ["user: more"]);
}

fn call_of(adapter: &Adapter, session: &dyn Session) -> Vec<Value> {
    let (admission, mut stream) = submit(session, prompt("hi"), "submit-1").unwrap();
    let events = drain(&mut stream, WAIT);
    valid(adapter, admission, events.clone());
    let calls = events
        .iter()
        .filter(|event| event.envelope_type.as_str().starts_with("action.call."));
    calls
        .map(|event| {
            json!([
                event.envelope_type.as_str(),
                payload(event)["error"]["message"]
            ])
        })
        .collect()
}

fn refused() -> Vec<Value> {
    vec![
        json!(["action.call.requested", null]),
        json!(["action.call.started", null]),
        json!(["action.call.failed", REJECTED]),
    ]
}

fn ran() -> Vec<Value> {
    vec![
        json!(["action.call.requested", null]),
        json!(["action.call.started", null]),
        json!(["action.call.completed", null]),
    ]
}

#[test]
fn a_call_the_session_policy_refuses_fails_without_running_and_the_model_is_told() {
    let outside = calls_to("Write", r#"{"path":"/etc/x"}"#);
    let (config, heard) = recorded(vec![outside, answers("done")]);
    let adapter = Adapter::new(config, |_, _| panic!("a refused call ran"))
        .with_permission_mode(PermissionMode::Ask)
        .with_workspace_root("/work");
    assert_eq!(call_of(&adapter, open(&adapter).as_ref()), refused());
    let last = said(&heard.try_iter().last().unwrap());
    assert_eq!(last.last().unwrap(), &format!("tool: {REJECTED}"));
}

#[test]
fn an_open_chooses_its_own_permission_mode_and_the_policy_follows_its_workspace() {
    let cases = [
        (PermissionMode::Bypass, json!({}), ran()),
        (PermissionMode::Ask, json!({}), refused()),
        (
            PermissionMode::Ask,
            json!({"permission_mode": "bypass"}),
            ran(),
        ),
        (
            PermissionMode::Bypass,
            json!({"permission_mode": "unknown"}),
            ran(),
        ),
        (
            PermissionMode::Bypass,
            json!({"permission_mode": "ask"}),
            refused(),
        ),
        (
            PermissionMode::Ask,
            json!({"workspace_root": "/other"}),
            ran(),
        ),
    ];
    for (own, named, expected) in cases {
        let read = calls_to("Read", r#"{"path":"/other/a"}"#);
        let adapter = adapter(config(vec![read, answers("done")]))
            .with_permission_mode(own)
            .with_workspace_root("/work");
        let metadata = json!({ "oxap": named });
        let request = OpenRequest {
            metadata: metadata.as_object().unwrap().clone(),
            ..opening()
        };
        let session = block_on(adapter.open(request)).unwrap();
        assert_eq!(call_of(&adapter, session.as_ref()), expected, "{named}");
    }
}

#[test]
fn a_session_follows_the_decisions_its_store_remembers() {
    let store = scratch("remembers");
    let remembered = json!({"decisions": [{
        "tool_name": "Shell",
        "operation": "shell",
        "command": "true",
        "decision": "allow",
    }]});
    std::fs::write(&store, remembered.to_string()).unwrap();
    let (adapter, _heard) = asking(vec![runs_true(), answers("done")]);
    let adapter = adapter.with_permission_store(&store);
    assert_eq!(call_of(&adapter, open(&adapter).as_ref()), ran());
    std::fs::remove_file(&store).unwrap();
}

fn scratch(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("oxap-{name}-{}.json", std::process::id()))
}

fn runs_true() -> Turn {
    calls_to("Shell", r#"{"command":"true","workspace_root":"/"}"#)
}

fn asking(turns: Vec<Turn>) -> (Adapter, Receiver<Vec<LoopMessage>>) {
    let (config, heard) = recorded(turns);
    let adapter = adapter(config)
        .with_permission_mode(PermissionMode::Ask)
        .with_workspace_root("/work");
    (adapter, heard)
}

fn answer(requested: &Envelope, choice: &str, granted: bool) -> InteractionResolution {
    let asked = payload(requested);
    let text = |field: &str| asked[field].as_str().unwrap().to_owned();
    InteractionResolution {
        run_id: text("run_id").into(),
        responded_by: text("responded_by").into(),
        permission: Some(PermissionResolveRequest {
            interaction_id: text("interaction_id").into(),
            requested_by: text("requested_by").into(),
            responded_by: text("responded_by").into(),
            session_id: text("session_id").into(),
            run_id: text("run_id").into(),
            choice_id: choice.into(),
            granted,
            ..PermissionResolveRequest::default()
        }),
        input: None,
    }
}

fn ask(session: &dyn Session, id: &str) -> (MessageSubmitResponse, EventStream, Vec<Envelope>) {
    let (admission, mut stream) = submit(session, prompt("build"), id).unwrap();
    let events = until(&mut stream, "action.permission.requested");
    (admission, stream, events)
}

fn answered(adapter: &Adapter, session: &dyn Session, choice: &str, granted: bool) -> String {
    let (admission, mut stream, mut events) = ask(session, choice);
    let asked = events.len();
    let resolution = answer(&events[asked - 1], choice, granted);
    block_on(session.resolve(resolution)).unwrap();
    events.extend(drain(&mut stream, WAIT));
    valid(adapter, admission, events.clone());
    assert_eq!(
        kinds(&events)[asked..asked + 3],
        [
            "run.status.updated",
            "action.permission.resolved",
            "run.status.updated"
        ]
    );
    assert_eq!(payload(&events[asked])["status"], "waiting_for_input");
    assert_eq!(payload(&events[asked + 2])["status"], "running");
    let resolved = payload(&events[asked + 1]);
    assert_eq!(resolved["outcome"], "resolved");
    assert_eq!(resolved["choice_id"], choice);
    assert_eq!(resolved["granted"], granted);
    kinds(&events)[asked + 3].to_owned()
}

#[test]
fn a_prompted_call_waits_for_its_declared_responder_and_runs_once_approved() {
    let (adapter, _heard) = asking(vec![runs_true(), answers("done")]);
    let session = open(&adapter);
    let (admission, mut stream, mut events) = ask(session.as_ref(), "submit-1");
    let asked_at = events.len();
    assert_eq!(
        kinds(&events)[asked_at - 3..],
        [
            "action.call.requested",
            "action.call.started",
            "action.permission.requested"
        ]
    );
    let requested = events[asked_at - 1].clone();
    let asked = payload(&requested);
    assert_eq!(asked["requested_by"], "oxap.agent");
    assert_eq!(asked["responded_by"], "client");
    assert_eq!(asked["tool_call_id"], "call-1");
    assert_eq!(asked["title"], "Shell");
    assert_eq!(
        asked["arguments_json"],
        json!({"command": "true", "workspace_root": "/"})
    );
    assert_eq!(
        asked["choices"],
        json!([
            {"id": "approve", "label": "Allow once"},
            {"id": "approve_always", "label": "Always allow"},
            {"id": "deny", "label": "Deny"},
            {"id": "reject_always", "label": "Always deny"},
        ])
    );
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.status, SessionStatus::WAITING_FOR_INPUT);
    assert_eq!(state.active_run_id, admission.run_id);
    let active = &state.active_runs[0];
    assert_eq!(active.status, RunStatus::WAITING_FOR_INPUT);
    let pending = active.pending_interactions[0].as_str();
    assert_eq!(asked["interaction_id"], pending);

    let refusal = |change: fn(&mut PermissionResolveRequest)| {
        let mut wrong = answer(&requested, "approve", true);
        change(wrong.permission.as_mut().unwrap());
        block_on(session.resolve(wrong)).unwrap_err()
    };
    let stranger = refusal(|answer| answer.responded_by = "stranger".into());
    assert_eq!(stranger, Error::WrongResponder);
    for wrong in [
        refusal(|answer| answer.requested_by = "elsewhere".into()),
        refusal(|answer| answer.run_id = "elsewhere".into()),
        refusal(|answer| answer.session_id = "elsewhere".into()),
        refusal(|answer| answer.interaction_id = "elsewhere".into()),
        refusal(|answer| answer.granted = false),
        refusal(|answer| answer.choice_id = "approve_forever".into()),
    ] {
        assert_eq!(wrong, Error::InvalidResolution);
    }
    let edits = refusal(|answer| {
        answer.updated_arguments_json = Some(serde_json::value::to_raw_value(&1).unwrap());
    });
    assert_eq!(refused_feature(edits), "action.permissions");

    let good = answer(&requested, "approve", true);
    assert_eq!(block_on(session.resolve(good.clone())), Ok(()));
    let again = block_on(session.resolve(good));
    assert_eq!(again, Err(Error::InteractionNotFound));
    events.extend(drain(&mut stream, WAIT));
    assert_eq!(
        kinds(&events)[asked_at..asked_at + 4],
        [
            "run.status.updated",
            "action.permission.resolved",
            "run.status.updated",
            "action.call.completed"
        ]
    );
    valid(&adapter, admission, events);
}

#[test]
fn a_one_time_answer_is_asked_again_and_an_always_answer_reaches_later_sessions() {
    let turns = (0..4).flat_map(|_| [runs_true(), answers("done")]);
    let (adapter, heard) = asking(turns.collect());
    let store = scratch("always");
    let adapter = adapter.with_permission_store(&store);
    let session = open(&adapter);
    let once = answered(&adapter, session.as_ref(), "approve", true);
    assert_eq!(once, "action.call.completed");
    let denied = answered(&adapter, session.as_ref(), "deny", false);
    assert_eq!(denied, "action.call.failed");
    let last = said(&heard.try_iter().last().unwrap());
    assert_eq!(last.last().unwrap(), &format!("tool: {REJECTED}"));
    let never = answered(&adapter, session.as_ref(), "reject_always", false);
    assert_eq!(never, "action.call.failed");
    let later = open(&adapter);
    assert_eq!(call_of(&adapter, later.as_ref()), refused());
    std::fs::remove_file(store.with_extension("json.lock")).unwrap();
    std::fs::remove_file(&store).unwrap();
}

#[test]
fn an_always_answer_lasts_the_session_and_leaves_a_store_it_could_not_read_alone() {
    let (adapter, _heard) = asking(vec![
        runs_true(),
        answers("done"),
        runs_true(),
        answers("done"),
    ]);
    let store = scratch("unreadable");
    std::fs::write(&store, "{not json").unwrap();
    let adapter = adapter.with_permission_store(&store);
    let session = open(&adapter);
    let always = answered(&adapter, session.as_ref(), "approve_always", true);
    assert_eq!(always, "action.call.completed");
    assert_eq!(call_of(&adapter, session.as_ref()), ran());
    assert_eq!(std::fs::read_to_string(&store).unwrap(), "{not json");
    std::fs::remove_file(&store).unwrap();
}

#[test]
fn cancelling_a_run_closes_its_open_permission_request_and_the_call_never_runs() {
    let (config, _heard) = recorded(vec![runs_true(), answers("ok")]);
    let adapter = Adapter::new(config, |_, _| panic!("a cancelled call ran"))
        .with_permission_mode(PermissionMode::Ask);
    let session = open(&adapter);
    let (admission, mut stream, mut events) = ask(session.as_ref(), "submit-1");
    let asked_at = events.len();
    let late = answer(&events[asked_at - 1], "approve", true);
    cancel(session.as_ref(), admission.run_id.as_ref()).unwrap();
    let refused = block_on(session.resolve(late));
    assert_eq!(refused, Err(Error::InteractionNotFound));
    events.extend(drain(&mut stream, WAIT));
    assert_eq!(
        kinds(&events)[asked_at..],
        [
            "run.status.updated",
            "run.status.updated",
            "action.call.cancelled",
            "action.permission.resolved",
            "run.cancelled"
        ]
    );
    assert_eq!(payload(&events[asked_at + 1])["status"], "cancelling");
    assert_eq!(payload(&events[asked_at + 3])["outcome"], "cancelled");
    valid(&adapter, admission, events);
    let events = run(&adapter, session.as_ref(), "more", "submit-2");
    assert_eq!(kinds(&events).last(), Some(&"run.completed"));
}

#[test]
fn a_call_that_reaches_the_policy_after_a_cancel_asks_nothing() {
    struct Slow(Sender<()>, Receiver<()>);
    impl Gate for Slow {
        fn approves(&self, _: &ToolCall) -> bool {
            self.0.send(()).unwrap();
            self.1.recv_timeout(WAIT).is_ok()
        }
    }
    let (reached, at_gate) = bounded(1);
    let (release, released) = bounded(1);
    let mut config = config(vec![runs_true()]);
    config.gate = Some(Arc::new(Slow(reached, released)));
    let adapter = adapter(config).with_permission_mode(PermissionMode::Ask);
    let session = open(&adapter);
    let (admission, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    let mut events = until(&mut stream, "action.call.started");
    at_gate.recv_timeout(WAIT).unwrap();
    cancel(session.as_ref(), admission.run_id.as_ref()).unwrap();
    release.send(()).unwrap();
    events.extend(drain(&mut stream, WAIT));
    let asked = kinds(&events).contains(&"action.permission.requested");
    assert!(!asked, "{:?}", kinds(&events));
    assert_eq!(kinds(&events).last(), Some(&"run.cancelled"));
    valid(&adapter, admission, events);
}

#[test]
fn dropping_a_session_closes_its_open_permission_request_before_failing_the_run() {
    let (adapter, _heard) = asking(vec![runs_true()]);
    let session = open(&adapter);
    let (admission, mut stream, mut events) = ask(session.as_ref(), "submit-1");
    let asked_at = events.len();
    drop(session);
    events.extend(drain(&mut stream, WAIT));
    assert_eq!(
        kinds(&events)[asked_at..],
        [
            "run.status.updated",
            "action.call.cancelled",
            "action.permission.resolved",
            "run.failed"
        ]
    );
    valid(&adapter, admission, events);
}

#[test]
fn a_gate_the_host_configured_still_refuses_calls_in_bypass_mode() {
    struct Closed;
    impl Gate for Closed {
        fn approves(&self, _: &ToolCall) -> bool {
            false
        }
    }
    let mut config = config(vec![calls("{}"), answers("done")]);
    config.gate = Some(Arc::new(Closed));
    let adapter = adapter(config);
    assert_eq!(call_of(&adapter, open(&adapter).as_ref()), refused());
}

#[test]
fn an_input_the_model_never_fit_is_not_sent_again() {
    let refused = Turn::Reply(vec![Event::Error {
        reason: "prompt is too long".into(),
    }]);
    let (config, heard) = recorded(vec![refused, answers("ok")]);
    let adapter = adapter(config);
    let session = open(&adapter);
    let events = run(&adapter, session.as_ref(), "oversized", "submit-1");
    assert_eq!(events.last().unwrap().envelope_type.as_str(), "run.failed");
    run(&adapter, session.as_ref(), "short", "submit-2");
    let last = said(&heard.try_iter().last().unwrap());
    assert_eq!(last, ["user: short"]);
}
