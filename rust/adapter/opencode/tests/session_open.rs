use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use futures::executor::block_on;
use oxap_adapter::{Adapter, Error, OpenRequest};
use oxap_adapter_opencode::adapter::{Adapter as OpenCode, Config};
use oxap_adapter_opencode::native::ModelRef;
use oxap_protocol::{Participant, SessionStatus, SupportLevel};

const NATIVE_ID: &str = "ses_fixture";
const RESPONSE: &str = r#"{"data":{"id":"ses_fixture","projectID":"prj_fixture","model":{"id":"recorded","providerID":"fixture"},"time":{"created":1,"updated":1}}}"#;
const READY: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"id\":\"evt_connected\",\"type\":\"server.connected\",\"data\":{}}\n\n";
const WAIT: Duration = Duration::from_secs(2);

fn request(stream: TcpStream) -> (TcpStream, String, String) {
    stream.set_read_timeout(Some(WAIT)).unwrap();
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    let mut size = 0;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length: ") {
            size = value.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; size];
    reader.read_exact(&mut body).unwrap();
    (reader.into_inner(), first, String::from_utf8(body).unwrap())
}

fn with_peer(serve_events: impl FnOnce(TcpStream) + Send + 'static) -> OpenCode {
    with_server(move |events, _listener| serve_events(events))
}

fn with_server(serve_events: impl FnOnce(TcpStream, TcpListener) + Send + 'static) -> OpenCode {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        let (mut create, first, body) = request(listener.accept().unwrap().0);
        assert_eq!(first, "POST /api/session HTTP/1.1\r\n");
        assert_eq!(
            body,
            r#"{"agent":"build","model":{"id":"requested","providerID":"fixture"}}"#
        );
        write!(
            create,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{RESPONSE}",
            RESPONSE.len()
        )
        .unwrap();
        drop(create);
        let (events, second, body) = request(listener.accept().unwrap().0);
        assert_eq!(second, "GET /api/event HTTP/1.1\r\n");
        assert!(body.is_empty());
        serve_events(events, listener);
    });
    OpenCode::new(Config {
        endpoint,
        agent: "build".into(),
        model: Some(ModelRef {
            id: "requested".into(),
            provider_id: "fixture".into(),
            ..ModelRef::default()
        }),
        request_timeout: Some(WAIT),
        ..Config::default()
    })
    .unwrap()
}

fn fixture(ready: bool) -> (OpenCode, Receiver<usize>) {
    let (send, eof) = mpsc::channel();
    let adapter = with_peer(move |mut events| {
        if ready {
            events.write_all(READY.as_bytes()).unwrap();
            send.send(events.read(&mut [0; 1]).unwrap()).unwrap();
        } else {
            events
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .unwrap();
        }
    });
    (adapter, eof)
}

fn open_request() -> OpenRequest {
    OpenRequest {
        session_id: "public-session".into(),
        participant: Participant {
            id: "user".into(),
            ..Participant::default()
        },
        ..OpenRequest::default()
    }
}

#[test]
fn open_projects_the_server_model_and_close_releases_the_subscription() {
    let (adapter, eof) = fixture(true);
    let descriptor = block_on(adapter.probe()).unwrap().capabilities;
    assert_eq!(descriptor.endpoint.id.as_str(), "opencode.server");
    assert_eq!(
        descriptor.features["session.open"].level,
        SupportLevel::NATIVE
    );
    assert_eq!(
        descriptor.features["session.state"].level,
        SupportLevel::EMULATED
    );
    assert_eq!(
        descriptor.features["session.message.submit"].level,
        SupportLevel::NATIVE
    );

    let session = block_on(adapter.open(open_request())).unwrap();
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.session_id.as_str(), "public-session");
    assert_eq!(state.status, SessionStatus::IDLE);
    assert_eq!(state.current_model_id, "fixture/recorded");
    assert_eq!(session.native_session_id().as_deref(), Some(NATIVE_ID));
    assert!(state.active_run_id.is_none());
    block_on(session.close()).unwrap();
    block_on(session.close()).unwrap();
    assert_eq!(block_on(session.state()).unwrap_err(), Error::SessionClosed);
    assert_eq!(eof.recv_timeout(WAIT).unwrap(), 0);
}

#[test]
fn open_needs_native_event_readiness_and_drop_releases_a_ready_subscription() {
    let (adapter, _) = fixture(false);
    let error = block_on(adapter.open(open_request())).err().unwrap();
    assert!(
        error.to_string().contains("before server.connected"),
        "{error}"
    );

    let (adapter, eof) = fixture(true);
    let session = block_on(adapter.open(open_request())).unwrap();
    drop(session);
    assert_eq!(eof.recv_timeout(WAIT).unwrap(), 0);
}

#[test]
fn idle_session_drains_the_shared_event_stream_until_close() {
    let (sent, delivered) = mpsc::channel();
    let (closed, eof) = mpsc::channel();
    let adapter = with_peer(move |mut stream| {
        stream.set_write_timeout(Some(WAIT)).unwrap();
        stream.write_all(READY.as_bytes()).unwrap();
        let payload = "a".repeat(32 * 1024);
        let foreign = format!(
            "data: {{\"id\":\"evt_foreign\",\"type\":\"session.text.delta\",\"data\":{{\"sessionID\":\"ses_other\",\"delta\":\"{payload}\"}}}}\n\n"
        );
        let writes = (0..256).try_for_each(|_| stream.write_all(foreign.as_bytes()));
        sent.send(writes).unwrap();
        closed.send(stream.read(&mut [0; 1])).unwrap();
    });
    let session = block_on(adapter.open(open_request())).unwrap();
    delivered.recv_timeout(WAIT * 3).unwrap().unwrap();
    assert_eq!(
        block_on(session.state()).unwrap().status,
        SessionStatus::IDLE
    );
    block_on(session.close()).unwrap();
    match eof.recv_timeout(WAIT).unwrap() {
        Ok(0) => {}
        Err(error) if error.kind() == ErrorKind::ConnectionReset => {}
        outcome => panic!("subscription did not close: {outcome:?}"),
    }
}

#[test]
fn open_timeout_expired_before_connect_sends_no_request() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let adapter = OpenCode::new(Config {
        endpoint: format!("http://{}", listener.local_addr().unwrap()),
        request_timeout: Some(Duration::ZERO),
        ..Config::default()
    })
    .unwrap();
    let error = block_on(adapter.open(open_request())).err().unwrap();
    assert!(error.to_string().contains("deadline reached"), "{error}");

    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn open_timeout_interrupts_the_write_when_a_peer_stops_reading() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let adapter = OpenCode::new(Config {
        endpoint: format!("http://{}", listener.local_addr().unwrap()),
        agent: "a".repeat(8 * 1024 * 1024),
        request_timeout: Some(Duration::from_millis(500)),
        ..Config::default()
    })
    .unwrap();
    let (send, result) = mpsc::channel();
    let opening = thread::spawn(move || {
        let _ = send.send(block_on(adapter.open(open_request())).err());
    });
    let (accepted, peer) = mpsc::channel();
    let server = thread::spawn(move || accepted.send(listener.accept().unwrap().0).unwrap());
    let peer = peer.recv_timeout(WAIT).unwrap();
    server.join().unwrap();
    let error = result
        .recv_timeout(WAIT)
        .expect("open remained blocked writing to an unread socket")
        .expect("open succeeded against an unread socket");
    assert!(
        error.to_string().starts_with("create OpenCode session:"),
        "{error}"
    );
    drop(peer);
    opening.join().unwrap();
}

#[test]
fn submit_reduces_frames_that_arrive_before_the_prompt_receipt() {
    verify_submit(false, None, ToolOutcome::Success);
}

#[test]
fn submit_ignores_a_synthetic_inbox_delivery_during_execution() {
    verify_submit(true, None, ToolOutcome::Failed);
}

#[test]
fn submit_formats_native_ids_from_an_injected_runtime() {
    verify_submit(
        false,
        Some(("external-1", "msg_external-1")),
        ToolOutcome::Success,
    );
    verify_submit(
        false,
        Some(("msg_tagged_1", "msg_tagged_1")),
        ToolOutcome::Success,
    );
}

#[test]
fn submit_settles_unfinished_tools_without_progress_on_terminal_frames() {
    verify_submit(false, None, ToolOutcome::Incomplete);
    verify_submit(false, None, ToolOutcome::Interrupted);
}

#[test]
fn submit_fails_when_a_tool_ends_twice() {
    verify_submit(false, None, ToolOutcome::DuplicateEnd);
}

#[derive(Clone, Copy)]
enum ToolOutcome {
    Success,
    Failed,
    DuplicateEnd,
    Incomplete,
    Interrupted,
}

fn verify_submit(
    synthetic: bool,
    ids: Option<(&'static str, &'static str)>,
    tool_outcome: ToolOutcome,
) {
    use futures::StreamExt;
    use oxap_adapter::runtime::Runtime;
    use oxap_adapter::SubmitRequest;
    use oxap_protocol::{
        ActionCallPayload, Admission, ContentDeltaPayload, ContentPartType, EnvelopeType, Message,
        MessageContent, MessageRole, RunCompletedPayload, RunFailedPayload,
    };
    use serde_json::json;

    let (finish, finished) = mpsc::channel();
    let adapter = with_server(move |mut events, listener| {
        events.write_all(READY.as_bytes()).unwrap();
        let (mut prompt, line, body) = request(listener.accept().unwrap().0);
        assert_eq!(line, "POST /api/session/ses_fixture/prompt HTTP/1.1\r\n");
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        let id = body["id"].as_str().unwrap();
        assert!(id.starts_with("msg_"));
        if let Some((_, expected)) = ids {
            assert_eq!(id, expected);
        }
        assert_eq!(body["delivery"], "steer");
        let mut frames = vec![("inbox.delivered", json!({"inboxID":id}))];
        if synthetic {
            frames.extend([
                ("inbox.enqueued", json!({"inboxID":"msg_child","item":{"type":"subagent","delivery":"queue","payload":{}}})),
                ("inbox.delivered", json!({"inboxID":"msg_child"})),
            ]);
        }
        frames.extend([
            (
                "reasoning.delta",
                json!({"delta":"th","ordinal":0,"assistantMessageID":"msg_assistant"}),
            ),
            (
                "reasoning.ended",
                json!({"text":"thought","ordinal":0,"assistantMessageID":"msg_assistant"}),
            ),
            (
                "text.delta",
                json!({"delta":"he","ordinal":0,"assistantMessageID":"msg_assistant"}),
            ),
            (
                "text.ended",
                json!({"text":"hello","ordinal":0,"assistantMessageID":"msg_assistant"}),
            ),
            ("tool.input.started", json!({"id":"call_a","name":"read","assistantMessageID":"msg_assistant"})),
            ("tool.called", json!({"id":"call_a","input":{"path":"fixture.txt"},"executed":true,"assistantMessageID":"msg_assistant"})),
            ("tool.progress", json!({"id":"call_a","metadata":{"read":1},"assistantMessageID":"msg_assistant"})),
        ]);
        let success = (
            "tool.success",
            json!({"id":"call_a","content":[{"type":"text","text":"ok"}],"executed":true,"assistantMessageID":"msg_assistant"}),
        );
        let failure = (
            "tool.failed",
            json!({"id":"call_a","error":{"type":"unknown","message":"read failed"},"executed":true,"assistantMessageID":"msg_assistant"}),
        );
        match tool_outcome {
            ToolOutcome::Success => frames.push(success),
            ToolOutcome::Failed => frames.push(failure),
            ToolOutcome::DuplicateEnd => frames.extend([success, failure]),
            ToolOutcome::Incomplete | ToolOutcome::Interrupted => {}
        }
        if matches!(tool_outcome, ToolOutcome::Interrupted) {
            frames.push((
                "execution.interrupted",
                json!({"reason":"native interrupt"}),
            ));
        } else {
            frames.extend([
                (
                    "step.ended",
                    json!({"finish":"stop","assistantMessageID":"msg_assistant","cost":0.25,"tokens":{"input":3,"output":4,"reasoning":2,"cache":{"read":5,"write":7}}}),
                ),
                ("execution.succeeded", json!({})),
            ]);
        }
        for (index, (kind, fields)) in frames.into_iter().enumerate() {
            let seq = index + 1;
            let mut data = fields.as_object().unwrap().clone();
            data.insert("sessionID".into(), NATIVE_ID.into());
            let mut frame = json!({
                "id":format!("evt_{seq}"), "type":format!("session.{kind}"), "data":data
            });
            if !kind.ends_with(".delta") && kind != "tool.progress" {
                frame["durable"] = json!({"aggregateID":NATIVE_ID,"seq":seq,"version":1});
            }
            write!(events, "data: {frame}\n\n").unwrap();
        }
        let response =
            json!({"data":{"id":id,"sessionID":NATIVE_ID,"type":"user","delivery":"steer"}});
        let response = response.to_string();
        write!(
            prompt,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{response}",
            response.len()
        )
        .unwrap();
        finish.send(events.read(&mut [0; 1]).unwrap()).unwrap();
    });
    let adapter = match ids {
        Some((issued, _)) => {
            let runtime = Runtime::default();
            adapter.with_runtime(runtime.clone().with_ids(move |kind| {
                if kind == "opencode-message" {
                    issued.into()
                } else {
                    runtime.new_id(kind)
                }
            }))
        }
        None => adapter,
    };
    let session = block_on(adapter.open(open_request())).unwrap();
    let (admission, stream) = block_on(session.submit(SubmitRequest {
        request: oxap_protocol::MessageSubmitRequest {
            session_id: "public-session".into(),
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text("hello"),
                ..Message::default()
            }],
            ..Default::default()
        },
        ..SubmitRequest::default()
    }))
    .unwrap_or_else(|error| panic!("submit: {error}"));
    assert_eq!(admission.admission, Admission::STARTED);
    let stream = block_on(stream.collect::<Vec<_>>())
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(stream.len(), 10);
    assert_eq!(stream[0].envelope_type, EnvelopeType::RUN_STARTED);
    assert_eq!(stream[9].run_id, admission.run_id);
    let expected_failure = match tool_outcome {
        ToolOutcome::DuplicateEnd => Some("opencode_invalid_tool_lifecycle"),
        ToolOutcome::Interrupted => Some("opencode_execution_interrupted"),
        _ => None,
    };
    let message_id = if let Some(code) = expected_failure {
        assert_eq!(stream[9].envelope_type, EnvelopeType::RUN_FAILED);
        let failure: RunFailedPayload = stream[9].decode_payload().unwrap();
        assert_eq!(failure.error.code, code);
        None
    } else {
        assert_eq!(stream[9].envelope_type, EnvelopeType::RUN_COMPLETED);
        let terminal: RunCompletedPayload = stream[9].decode_payload().unwrap();
        let parts = terminal.final_response.content.parts().unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].reasoning, "thought");
        assert_eq!(parts[1].text, "hello");
        assert_eq!(terminal.stop_reason, "stop");
        let usage = terminal.usage.expect("native step usage");
        assert_eq!(usage.input_tokens, Some(3));
        assert_eq!(usage.output_tokens, Some(6));
        assert_eq!(usage.reasoning_tokens, Some(2));
        assert_eq!(usage.cache_read_input_tokens, Some(5));
        assert_eq!(usage.cache_write_input_tokens, Some(7));
        assert_eq!(usage.total_tokens, Some(21));
        assert_eq!(
            stream[9].extensions["io.github.anomalyco.opencode.cost"].get(),
            r#"{"total_cost_usd":0.25}"#
        );
        terminal.final_response.id
    };
    for (index, (kind, fragment)) in [
        (ContentPartType::REASONING, "th"),
        (ContentPartType::REASONING, "ought"),
        (ContentPartType::TEXT, "he"),
        (ContentPartType::TEXT, "llo"),
    ]
    .into_iter()
    .enumerate()
    {
        let envelope = &stream[index + 1];
        assert_eq!(envelope.envelope_type, EnvelopeType::CONTENT_DELTA);
        assert_eq!(envelope.sequence, Some(index as u64 + 2));
        let delta: ContentDeltaPayload = envelope.decode_payload().unwrap();
        assert_eq!(delta.part.part_type, kind);
        if message_id.is_some() {
            assert_eq!(delta.message_id, message_id);
        }
        assert_eq!(
            format!("{}{}", delta.part.reasoning, delta.part.text),
            fragment
        );
    }
    let tool = &stream[5..9];
    let outcome = match tool_outcome {
        ToolOutcome::Failed | ToolOutcome::Incomplete => EnvelopeType::ACTION_CALL_FAILED,
        ToolOutcome::Interrupted => EnvelopeType::ACTION_CALL_CANCELLED,
        _ => EnvelopeType::ACTION_CALL_COMPLETED,
    };
    assert_eq!(
        tool.iter()
            .map(|event| event.envelope_type.clone())
            .collect::<Vec<_>>(),
        [
            EnvelopeType::ACTION_CALL_REQUESTED,
            EnvelopeType::ACTION_CALL_STARTED,
            EnvelopeType::ACTION_CALL_PROGRESS,
            outcome
        ]
    );
    let requested: ActionCallPayload = tool[0].decode_payload().unwrap();
    assert_eq!(requested.name, "read");
    assert_eq!(
        requested.requested_by.as_ref().unwrap().as_str(),
        "opencode.server"
    );
    assert_eq!(requested.execution_owner.as_str(), "opencode-server");
    assert!(requested
        .arguments_json
        .as_ref()
        .unwrap()
        .get()
        .contains("fixture.txt"));
    assert_eq!(tool[1].in_reply_to.as_ref(), Some(&tool[0].id));
    for event in &tool[2..] {
        assert_eq!(event.in_reply_to.as_ref(), Some(&tool[1].id));
    }
    for event in tool {
        assert_eq!(event.tool_call_id.as_ref(), Some(&requested.tool_call_id));
    }
    let ended: ActionCallPayload = tool[3].decode_payload().unwrap();
    assert!(ended.progress.is_none(), "{ended:?}");
    match tool_outcome {
        ToolOutcome::Success | ToolOutcome::DuplicateEnd => assert_eq!(
            serde_json::from_str::<serde_json::Value>(ended.result.unwrap().get()).unwrap(),
            json!([{"type":"text","text":"ok"}])
        ),
        ToolOutcome::Failed => assert_eq!(ended.error.unwrap().message, "read failed"),
        ToolOutcome::Incomplete => assert_eq!(ended.error.unwrap().code, "incomplete_tool"),
        ToolOutcome::Interrupted => {}
    }
    assert_eq!(
        block_on(session.state()).unwrap().status,
        SessionStatus::IDLE
    );
    block_on(session.close()).unwrap();
    assert_eq!(finished.recv_timeout(WAIT).unwrap(), 0);
}

#[test]
fn submit_keeps_the_admitted_run_when_its_native_receipt_is_uncertain() {
    use futures::StreamExt;
    use oxap_adapter::SubmitRequest;
    use oxap_protocol::{
        Admission, EffectiveDeliveryMode, EnvelopeType, Message, MessageContent, MessageRole,
        MessageSubmitRequest, RunFailedPayload, RunStatus,
    };
    use serde_json::json;

    for (status, code, settled_by) in [
        (None, "opencode_admission_ambiguous", "inferred"),
        (Some(409), "opencode_admission_ambiguous", ""),
        (Some(200), "opencode_foreign_admission", ""),
    ] {
        let (closed, eof) = mpsc::channel();
        let adapter = with_server(move |mut events, listener| {
            events.write_all(READY.as_bytes()).unwrap();
            let (mut prompt, _, body) = request(listener.accept().unwrap().0);
            let body: serde_json::Value = serde_json::from_str(&body).unwrap();
            let delivered = json!({
                "id":"evt_delivery","type":"session.inbox.delivered",
                "durable":{"aggregateID":NATIVE_ID,"seq":1,"version":1},
                "data":{"sessionID":NATIVE_ID,"inboxID":body["id"]}
            });
            write!(events, "data: {delivered}\n\n").unwrap();
            if let Some(status) = status {
                let receipt = if status == 200 {
                    json!({"data":{"id":"msg_foreign","sessionID":NATIVE_ID,"type":"user","delivery":"steer"}})
                } else {
                    json!({"_tag":"SessionBusy"})
                }
                .to_string();
                write!(
                    prompt,
                    "HTTP/1.1 {status} Response\r\nContent-Length: {}\r\n\r\n{receipt}",
                    receipt.len()
                )
                .unwrap();
            }
            drop(prompt);
            closed.send(events.read(&mut [0; 1])).unwrap();
        });
        let session = block_on(adapter.open(open_request())).unwrap();
        let (admitted, stream) = block_on(session.submit(SubmitRequest {
            request: MessageSubmitRequest {
                session_id: "public-session".into(),
                messages: vec![Message {
                    role: MessageRole::USER,
                    content: MessageContent::from_text("hello"),
                    ..Message::default()
                }],
                ..MessageSubmitRequest::default()
            },
            ..SubmitRequest::default()
        }))
        .unwrap_or_else(|error| panic!("submit: {error}"));
        assert!(admitted.accepted);
        assert_eq!(admitted.admission, Admission::QUEUED);
        assert_eq!(admitted.status, RunStatus::QUEUED);
        assert_eq!(admitted.effective_delivery, EffectiveDeliveryMode::QUEUE);
        assert!(admitted.message_ids.is_empty());
        let emitted = block_on(stream.collect::<Vec<_>>())
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(emitted.len(), 1);
        assert_eq!(emitted[0].envelope_type, EnvelopeType::RUN_FAILED);
        assert_eq!(emitted[0].run_id, admitted.run_id);
        assert_eq!(emitted[0].sequence, Some(1));
        let failed: RunFailedPayload = emitted[0].decode_payload().unwrap();
        assert_eq!(failed.error.code, code);
        assert_eq!(failed.settled_by, settled_by);
        assert_eq!(block_on(session.state()).unwrap_err(), Error::SessionClosed);
        match eof.recv_timeout(WAIT).unwrap() {
            Ok(0) => {}
            Err(error) if error.kind() == ErrorKind::ConnectionReset => {}
            other => panic!("subscription did not close: {other:?}"),
        }
    }
}

#[test]
fn queued_prompt_waits_for_its_own_delivery() {
    verify_queue(false);
}

#[test]
fn queued_prompt_can_promote_when_the_previous_terminal_was_missing() {
    verify_queue(true);
}

fn verify_queue(early_promotion: bool) {
    use futures::StreamExt;
    use oxap_adapter::SubmitRequest;
    use oxap_protocol::{
        Admission, EffectiveDeliveryMode, EnvelopeType, Message, MessageContent, MessageRole,
        MessageSubmitRequest, RequestedDeliveryMode, RunCompletedPayload, RunStatus,
    };
    use serde_json::json;

    let (release, released) = mpsc::channel();
    let adapter = with_server(move |mut events, listener| {
        events.write_all(READY.as_bytes()).unwrap();
        let mut emit = |seq, kind: &str, fields: serde_json::Value| {
            let mut data = fields.as_object().unwrap().clone();
            data.insert("sessionID".into(), NATIVE_ID.into());
            let frame = json!({
                "id":format!("evt_{seq}"), "type":format!("session.{kind}"),
                "durable":{"aggregateID":NATIVE_ID,"seq":seq,"version":1}, "data":data
            });
            write!(events, "data: {frame}\n\n").unwrap();
        };
        let receive_prompt = |delivery: &str| {
            let (mut connection, _, raw) = request(listener.accept().unwrap().0);
            let prompt: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(prompt["delivery"], delivery);
            let id = prompt["id"].as_str().unwrap().to_owned();
            let reply =
                json!({"data":{"id":id,"sessionID":NATIVE_ID,"type":"user","delivery":delivery}})
                    .to_string();
            write!(
                connection,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
            id
        };
        let first = receive_prompt(if early_promotion { "queue" } else { "steer" });
        emit(1, "inbox.delivered", json!({"inboxID":first}));
        let second = receive_prompt("queue");
        released.recv_timeout(WAIT).unwrap();
        if !early_promotion {
            emit(2, "execution.succeeded", json!({}));
        }
        emit(3, "inbox.delivered", json!({"inboxID":second}));
        emit(4, "execution.succeeded", json!({}));
        let _ = events.read(&mut [0; 1]);
    });
    let session = block_on(adapter.open(open_request())).unwrap();
    let submit = |delivery| SubmitRequest {
        request: MessageSubmitRequest {
            session_id: "public-session".into(),
            delivery,
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text("hello"),
                ..Message::default()
            }],
            ..MessageSubmitRequest::default()
        },
        ..SubmitRequest::default()
    };
    let first_delivery = if early_promotion {
        RequestedDeliveryMode::QUEUE
    } else {
        RequestedDeliveryMode::AUTO
    };
    let (first, mut first_events) = block_on(session.submit(submit(first_delivery))).unwrap();
    assert_eq!(
        first.admission,
        if early_promotion {
            Admission::QUEUED
        } else {
            Admission::STARTED
        }
    );
    let started = block_on(first_events.next()).unwrap().unwrap();
    assert_eq!(started.envelope_type, EnvelopeType::RUN_STARTED);
    let (second, second_events) = block_on(session.submit(submit(RequestedDeliveryMode::AUTO)))
        .unwrap_or_else(|error| panic!("cannot reserve behind the running prompt: {error}"));
    assert_eq!(second.admission, Admission::QUEUED);
    assert_eq!(second.effective_delivery, EffectiveDeliveryMode::QUEUE);
    assert_eq!(second.delivery_resolution, "session_busy");
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.active_run_id, first.run_id);
    assert_eq!(state.active_runs[1].status, RunStatus::QUEUED);
    assert_eq!(Some(&state.active_runs[1].run_id), second.run_id.as_ref());
    assert_eq!(state.active_runs[1].queue_position, Some(1));
    assert!(matches!(
        block_on(session.submit(submit(RequestedDeliveryMode::AUTO))),
        Err(Error::RunActive)
    ));
    release.send(()).unwrap();
    let terminal = block_on(first_events.next()).unwrap().unwrap();
    assert_eq!(terminal.envelope_type, EnvelopeType::RUN_COMPLETED);
    assert_eq!(terminal.run_id, first.run_id);
    let completed: RunCompletedPayload = terminal.decode_payload().unwrap();
    assert_eq!(
        completed.settled_by,
        if early_promotion { "inferred" } else { "" }
    );
    let second_events = block_on(second_events.collect::<Vec<_>>())
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(second_events.len(), 2);
    assert_eq!(second_events[0].envelope_type, EnvelopeType::RUN_STARTED);
    assert_eq!(second_events[0].sequence, Some(1));
    assert_eq!(second_events[1].envelope_type, EnvelopeType::RUN_COMPLETED);
    assert_eq!(second_events[1].run_id, second.run_id);
    assert_eq!(
        block_on(session.state()).unwrap().status,
        SessionStatus::IDLE
    );
    block_on(session.close()).unwrap();
}

#[test]
fn submit_reports_step_failure_details_at_execution_settlement() {
    use futures::StreamExt;
    use oxap_adapter::SubmitRequest;
    use oxap_protocol::{
        EnvelopeType, Message, MessageContent, MessageRole, MessageSubmitRequest, RunFailedPayload,
    };
    use serde_json::{json, Value};

    for (top, nested, code, expected_retry) in [
        (Value::Null, json!(1500), "opencode_step_failed", Some(1500)),
        (json!(0), json!(1500), "opencode_step_failed", Some(0)),
        (Value::Null, Value::Null, "opencode_step_failed", None),
        (json!(-1), json!(1500), "opencode_invalid_step_event", None),
        (json!(0), json!(1.5), "opencode_invalid_step_event", None),
    ] {
        let adapter = with_server(move |mut events, listener| {
            events.write_all(READY.as_bytes()).unwrap();
            let (mut prompt, _, body) = request(listener.accept().unwrap().0);
            let body: Value = serde_json::from_str(&body).unwrap();
            let id = &body["id"];
            let reply =
                json!({"data":{"id":id,"sessionID":NATIVE_ID,"type":"user","delivery":"steer"}})
                    .to_string();
            write!(
                prompt,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
            for (index, (kind, data)) in [
                ("inbox.delivered", json!({"sessionID":NATIVE_ID,"inboxID":id})),
                ("step.failed", json!({"sessionID":NATIVE_ID,"assistantMessageID":"msg_assistant","retryAfterMs":top,"cost":0.5,
                    "error":{"type":"api","message":"provider rate limited","retryAfterMs":nested}})),
                ("execution.failed", json!({"sessionID":NATIVE_ID,"error":{"type":"unknown","message":"generic execution error"}})),
            ].into_iter().enumerate() {
                let seq = index + 1;
                let frame = json!({"id":format!("evt_{seq}"),"type":format!("session.{kind}"),
                    "durable":{"aggregateID":NATIVE_ID,"seq":seq,"version":1}, "data":data});
                write!(events, "data: {frame}\n\n").unwrap();
            }
            let _ = events.read(&mut [0; 1]);
        });
        let session = block_on(adapter.open(open_request())).unwrap();
        let (admission, stream) = block_on(session.submit(SubmitRequest {
            request: MessageSubmitRequest {
                session_id: "public-session".into(),
                messages: vec![Message {
                    role: MessageRole::USER,
                    content: MessageContent::from_text("hello"),
                    ..Message::default()
                }],
                ..MessageSubmitRequest::default()
            },
            ..SubmitRequest::default()
        }))
        .unwrap();
        let events = block_on(stream.collect::<Vec<_>>())
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].envelope_type, EnvelopeType::RUN_FAILED);
        assert_eq!(events[1].run_id, admission.run_id);
        let failure: RunFailedPayload = events[1].decode_payload().unwrap();
        assert_eq!(failure.error.code, code);
        assert_eq!(failure.retry_after_ms, expected_retry);
        if code == "opencode_step_failed" {
            assert_eq!(failure.error.message, "provider rate limited");
            assert_eq!(
                events[1].extensions["io.github.anomalyco.opencode.cost"].get(),
                r#"{"total_cost_usd":0.5}"#
            );
        }
        block_on(session.close()).unwrap();
    }
}
