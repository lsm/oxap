use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

use oxap_client::{AgentServiceClient, Error, Session, StreamError};
use oxap_protocol::{
    Envelope, EnvelopeType, Message, MessageContent, MessageRole, MessageSubmitRequest,
    RequestedDeliveryMode, RunId, SessionId, SessionOpenRequest, SessionOpenResponse, ToolCallId,
};
use oxap_serve::http::{serve_http, HttpOptions};
use oxap_serve::{Hub, Registry};

fn hub() -> AgentServiceClient {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let hub = Hub::new(Registry::default_registry());
    std::thread::spawn(move || serve_http(&hub, listener, &HttpOptions::default()));
    AgentServiceClient::new(&addr.to_string()).unwrap()
}

fn stub(status: &'static str, content_type: &'static str, body: String) -> Session {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut length = 0;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header.trim().is_empty() {
                    break;
                }
                if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let (status, content_type, reply) = if line.starts_with("POST ") {
                let mut raw = vec![0; length];
                std::io::Read::read_exact(&mut reader, &mut raw).unwrap();
                let request = Envelope::parse(&raw).unwrap();
                let payload = SessionOpenResponse {
                    session_id: SessionId::new("s-1"),
                    ..SessionOpenResponse::default()
                };
                let mut opened =
                    Envelope::new(EnvelopeType::SESSION_OPEN_RESPONSE, "o", &payload).unwrap();
                opened.in_reply_to = Some(request.id);
                opened.session_id = Some(SessionId::new("s-1"));
                (
                    "200 OK",
                    "application/json",
                    serde_json::to_string(&opened).unwrap(),
                )
            } else {
                (status, content_type, body.clone())
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                reply.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(reply.as_bytes()).unwrap();
        }
    });
    AgentServiceClient::new(&addr.to_string())
        .unwrap()
        .open("memory", SessionOpenRequest::default())
        .unwrap()
}

fn event(kind: &str, run: &str, sequence: u64, payload: &str) -> String {
    let mut envelope = Envelope::new(
        EnvelopeType::from(kind.to_owned()),
        format!("e-{run}-{sequence}"),
        &serde_json::from_str::<serde_json::Value>(payload).unwrap(),
    )
    .unwrap();
    envelope.session_id = Some(SessionId::new("s-1"));
    envelope.run_id = (!run.is_empty()).then(|| RunId::new(run));
    envelope.sequence = Some(sequence);
    format!("data: {}\n\n", serde_json::to_string(&envelope).unwrap())
}

fn sse(frames: &[String]) -> Session {
    stub(
        "200 OK",
        "text/event-stream; charset=utf-8",
        frames.concat(),
    )
}

fn drain(session: &Session) -> (Vec<(String, u64)>, Option<Error>) {
    let mut seen = Vec::new();
    for item in session.events().unwrap() {
        match item {
            Ok(envelope) => seen.push((
                envelope.envelope_type.as_str().to_owned(),
                envelope.sequence.unwrap(),
            )),
            Err(err) => return (seen, Some(err)),
        }
    }
    (seen, None)
}

fn stream_error(session: &Session) -> StreamError {
    match drain(session).1 {
        Some(Error::Stream(err)) => err,
        other => panic!("want a stream error, got {other:?}"),
    }
}

#[test]
fn a_stream_opened_before_submit_yields_the_whole_run_and_ends_at_its_terminal_on_a_live_hub() {
    let session = hub().open("memory", SessionOpenRequest::default()).unwrap();
    let events = session.events().unwrap();
    let run = session
        .submit(MessageSubmitRequest {
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text("hello"),
                ..Message::default()
            }],
            delivery: RequestedDeliveryMode::AUTO,
            ..MessageSubmitRequest::default()
        })
        .unwrap()
        .run_id
        .unwrap();
    session.cancel(run.clone()).unwrap();

    let mut sequences = Vec::new();
    let mut types = Vec::new();
    for envelope in events {
        let envelope = envelope.unwrap();
        assert_eq!(envelope.session_id.as_ref(), Some(session.id()));
        if envelope.run_id.as_ref() == Some(&run) {
            sequences.push(envelope.sequence.unwrap());
            types.push(envelope.envelope_type.as_str().to_owned());
        }
    }
    assert_eq!(types.first().map(String::as_str), Some("run.started"));
    assert_eq!(types.last().map(String::as_str), Some("run.cancelled"));
    assert_eq!(sequences, (1..=sequences.len() as u64).collect::<Vec<_>>());
}

#[test]
fn session_events_pass_unknown_frames_are_skipped_a_run_joins_mid_way_and_its_terminal_ends_it() {
    let session = sse(&[
        event("session.state.updated", "", 7, "{}"),
        "event: keepalive\ndata: {}\n\n".into(),
        event("run.started", "r-1", 3, "{}"),
        format!("id: r-1:4\n{}", event("run.completed", "r-1", 4, "{}")),
        "data: {}\n\n".into(),
    ]);
    let (seen, err) = drain(&session);
    assert!(err.is_none(), "{err:?}");
    assert_eq!(
        seen,
        vec![
            ("session.state.updated".into(), 7),
            ("run.started".into(), 3),
            ("run.completed".into(), 4)
        ]
    );
}

#[test]
fn a_repeated_or_skipped_sequence_is_refused() {
    let repeated = sse(&[
        event("run.started", "r-1", 1, "{}"),
        event("run.progress", "r-1", 1, "{}"),
    ]);
    assert!(matches!(
        stream_error(&repeated),
        StreamError::DuplicateSequence { sequence: 1, .. }
    ));
    let skipped = sse(&[
        event("run.started", "r-1", 1, "{}"),
        event("run.progress", "r-1", 3, "{}"),
    ]);
    assert!(matches!(
        stream_error(&skipped),
        StreamError::SequenceGap {
            expected: 2,
            observed: 3,
            ..
        }
    ));
}

#[test]
fn a_frame_disagreeing_with_its_envelope_is_malformed() {
    for (frames, text) in [
        (
            vec![format!("id: 2\n{}", event("run.started", "r-1", 1, "{}"))],
            "frame id 2 disagrees",
        ),
        (
            vec![format!(
                "id: r-9:1\n{}",
                event("run.started", "r-1", 1, "{}")
            )],
            "frame id names run",
        ),
        (vec!["data: [1]\n\n".into()], "not an envelope"),
        (
            vec![event("run.started", "r-1", 1, "{}").replace("s-1", "s-2")],
            "on the \"s-1\" stream",
        ),
    ] {
        match stream_error(&sse(&frames)) {
            StreamError::Malformed(detail) => assert!(detail.contains(text), "{detail}"),
            other => panic!("want malformed {text}, got {other:?}"),
        }
    }
}

#[test]
fn a_connection_lost_before_the_terminal_ends_the_stream_with_a_disconnect() {
    let lost = sse(&[event("run.started", "r-1", 1, "{}")]);
    let (seen, err) = drain(&lost);
    assert_eq!(seen.len(), 1);
    match err {
        Some(Error::Stream(StreamError::Disconnect {
            run_id,
            last_sequence: 1,
            ..
        })) => assert_eq!(run_id.as_str(), "r-1"),
        other => panic!("want a disconnect, got {other:?}"),
    }
}

#[test]
fn a_refused_or_non_sse_stream_is_a_server_error() {
    let refused = stub(
        "404 Not Found",
        "application/json",
        r#"{"error":"no such session"}"#.into(),
    );
    match refused.events() {
        Err(Error::Server(server)) => assert_eq!(server.status, 404),
        other => panic!("want a 404, got {other:?}"),
    }
    let plain = stub("200 OK", "application/json", "{}".into());
    match plain.events() {
        Err(Error::Server(server)) => {
            assert!(server.message.contains("want text/event-stream"))
        }
        other => panic!("want a content type refusal, got {other:?}"),
    }
}

fn scoped(payload: &str, tool_call: Option<&str>) -> String {
    let mut envelope = Envelope::new(
        EnvelopeType::from("action.call.started".to_owned()),
        "e-scoped",
        &serde_json::from_str::<serde_json::Value>(payload).unwrap(),
    )
    .unwrap();
    envelope.session_id = Some(SessionId::new("s-1"));
    envelope.run_id = Some(RunId::new("r-1"));
    envelope.tool_call_id = tool_call.map(ToolCallId::new);
    envelope.sequence = Some(1);
    format!("data: {}\n\n", serde_json::to_string(&envelope).unwrap())
}

#[test]
fn an_event_whose_payload_names_another_session_run_or_tool_call_is_malformed() {
    for (frame, text) in [
        (
            scoped(r#"{"session_id":"s-other","run_id":"r-1"}"#, None),
            "payload names session \"s-other\", envelope \"s-1\"",
        ),
        (
            scoped(r#"{"session_id":7}"#, None),
            "payload names session \"\", envelope \"s-1\"",
        ),
        (
            scoped(r#"{"session_id":"s-1","run_id":"r-other"}"#, None),
            "payload names run \"r-other\", envelope \"r-1\"",
        ),
        (
            scoped(r#"{"tool_call_id":"tc-other"}"#, Some("tc-1")),
            "payload names tool call \"tc-other\", envelope \"tc-1\"",
        ),
    ] {
        match stream_error(&sse(&[frame])) {
            StreamError::Malformed(detail) => assert!(detail.contains(text), "{detail}"),
            other => panic!("want malformed {text}, got {other:?}"),
        }
    }
}

#[test]
fn an_event_whose_payload_agrees_with_its_envelope_or_names_no_scope_is_delivered() {
    let session = sse(&[
        scoped(
            r#"{"session_id":"s-1","run_id":"r-1","tool_call_id":"tc-1"}"#,
            Some("tc-1"),
        ),
        event("run.progress", "r-1", 2, r#"{"tool_call_id":"tc-9"}"#),
        event("run.completed", "r-1", 3, "[1]"),
    ]);
    let (seen, err) = drain(&session);
    assert!(err.is_none(), "{err:?}");
    assert_eq!(seen.len(), 3);
}

#[test]
fn an_overflow_signal_ends_the_stream_naming_the_run_and_last_sequence() {
    let session = sse(&[
        event("run.started", "r-1", 1, "{}"),
        "event: oxap-overflow\ndata: {\"run_id\":\"dropped-run\",\"last_sequence\":7,\"message\":\"fell behind\"}\n\n".into(),
        event("run.progress", "r-1", 2, "{}"),
    ]);
    let (seen, err) = drain(&session);
    assert_eq!(seen, vec![("run.started".into(), 1)]);
    let Some(Error::Stream(err)) = err else {
        panic!("want an overflow, got {err:?}");
    };
    assert_eq!(
        err.to_string(),
        "client: event stream overflowed behind sequence 7 (run dropped-run); resume with a cursor after it"
    );
    match err {
        StreamError::Overflow {
            run_id,
            last_sequence: 7,
            message,
        } => assert_eq!(
            (run_id.as_str(), message.as_str()),
            ("dropped-run", "fell behind")
        ),
        other => panic!("want an overflow, got {other:?}"),
    }
}

#[test]
fn a_replay_gap_signal_ends_the_stream_naming_the_retained_window() {
    let session = sse(&[
        event("run.started", "r-1", 1, "{}"),
        "event: oxap-replay-gap\ndata: {\"requested_after\":2,\"oldest_available\":5,\"latest_available\":9,\"message\":\"expired\"}\n\n".into(),
    ]);
    let (seen, err) = drain(&session);
    assert_eq!(seen.len(), 1);
    let Some(Error::Stream(err)) = err else {
        panic!("want a replay gap, got {err:?}");
    };
    assert_eq!(
        err.to_string(),
        "client: replay cursor 2 expired (retained 5 through 9); resume at or after 4"
    );
    match err {
        StreamError::ReplayGap {
            run_id,
            requested_after: 2,
            oldest_available: 5,
            latest_available: 9,
            message,
        } => assert_eq!((run_id.as_str(), message.as_str()), ("r-1", "expired")),
        other => panic!("want a replay gap, got {other:?}"),
    }
}

#[test]
fn a_signal_whose_payload_does_not_decode_is_malformed() {
    for name in ["oxap-overflow", "oxap-replay-gap"] {
        match stream_error(&sse(&[format!("event: {name}\ndata: [1]\n\n")])) {
            StreamError::Malformed(detail) => {
                assert!(
                    detail.contains("signal frame payload did not decode"),
                    "{detail}"
                )
            }
            other => panic!("want malformed for {name}, got {other:?}"),
        }
    }
}
