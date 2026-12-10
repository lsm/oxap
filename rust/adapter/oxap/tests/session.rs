mod support;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{unbounded, Receiver, Sender};
use futures::executor::block_on;
use oxap_adapter::testkit::{drain, next, RunTrace};
use oxap_adapter::{
    Adapter as _, Error, EventStream, OpenRequest, ResumeRequest, Session, SubmitRequest,
};
use oxap_adapter_oxap::Adapter;
use oxap_agent::{Config, ProviderStreamer, Streamer, TurnRequest};
use oxap_inference_serve::Runner;
use oxap_protocol::{
    Envelope, Message, MessageContent, MessageRole, MessageSubmitRequest, MessageSubmitResponse,
    Participant, RequestedDeliveryMode, SessionStatus, ToolDefinition,
};
use oxap_provider::{ContentPart, Event, Message as LoopMessage, ToolResult, UserContent};
use oxap_provider_catalog::{Catalog, Endpoint, EnvironmentValue, Provider};
use serde_json::{json, Value};
use support::*;

const WAIT: Duration = Duration::from_secs(10);

struct Recording {
    script: Arc<dyn Streamer>,
    asked: Sender<Vec<LoopMessage>>,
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
    Adapter::new(config, |call| ToolResult {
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
    let descriptor = block_on(adapter.probe()).unwrap();
    RunTrace {
        opened: Some(opening()),
        ..RunTrace::new(admission, descriptor, events)
    }
    .assert_valid();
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
fn a_running_session_refuses_a_second_submit_and_a_close_and_fails_the_run_when_dropped() {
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
    let second = submit(session.as_ref(), prompt("and"), "submit-2");
    assert_eq!(second.err(), Some(Error::RunActive));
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
    let queued = MessageSubmitRequest {
        delivery: RequestedDeliveryMode::QUEUE,
        ..prompt("hi")
    };
    assert_eq!(
        refused_feature(refusal(queued)),
        "session.message.delivery.queue"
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
    let cancel = block_on(session.cancel("run-1".into())).err().unwrap();
    assert_eq!(refused_feature(cancel), "run.cancel");
    let resume = block_on(session.resume(ResumeRequest::default()));
    assert_eq!(refused_feature(resume.err().unwrap()), "run.replay");

    assert_eq!(block_on(session.close()), Ok(()));
    assert_eq!(refusal(prompt("hi")), Error::SessionClosed);
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.status, SessionStatus::CLOSED);
}

#[test]
fn an_open_is_refused_without_a_participant_or_with_a_feature_it_does_not_offer() {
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
    let provides = OpenRequest {
        tools: vec![ToolDefinition::default()],
        ..opening()
    };
    assert_eq!(refused_feature(refusal(provides)), "action.tools.provide");
    let reasons = OpenRequest {
        reasoning_level: "high".into(),
        ..opening()
    };
    assert_eq!(refused_feature(refusal(reasons)), "session.reasoning");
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
    let adapter = Adapter::new(config, |_| panic!("a broken tool"));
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
