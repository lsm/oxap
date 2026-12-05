use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use oxap_adapter_opencode::client::{Client, CreateSessionRequest, Error, Options};
use oxap_adapter_opencode::native::{self, ModelRef, PromptRequest};

const SESSION_INFO: &str = r#"{"id":"ses_test0000000000000000","projectID":"prj_1","cost":0,"tokens":{"input":0,"output":0,"reasoning":0,"cache":{"read":0,"write":0}},"time":{"created":1,"updated":1},"title":"","location":{"directory":"/w"}}"#;

fn serve(responses: Vec<String>, options: Options) -> (Client, mpsc::Receiver<String>) {
    serve_at("/", responses, options)
}

fn serve_at(
    base: &str,
    responses: Vec<String>,
    options: Options,
) -> (Client, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}{base}", listener.local_addr().unwrap());
    let (sender, requests) = mpsc::channel();
    thread::spawn(move || {
        let mut open = Vec::new();
        for response in responses {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut request = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                request.push_str(&line);
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            request.push_str(&String::from_utf8(body).unwrap());
            sender.send(request).unwrap();
            reader.get_mut().write_all(response.as_bytes()).unwrap();
            open.push(reader);
        }
        thread::park();
    });
    (Client::new(&endpoint, options).unwrap(), requests)
}

fn ok(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

fn data(body: &str) -> String {
    ok(&format!(r#"{{"data":{body}}}"#))
}

#[test]
fn create_session_sends_the_go_body_and_basic_auth_and_decodes_the_session() {
    let options = Options {
        username: "opencode".into(),
        password: "secret".into(),
        frame_limit: 0,
    };
    let (client, requests) = serve(vec![data(SESSION_INFO)], options);
    let model = ModelRef {
        id: "m<1>".into(),
        provider_id: "p&q".into(),
        variant: String::new(),
    };
    let request = CreateSessionRequest {
        id: "ses_test0000000000000000".into(),
        agent: "build".into(),
        model: Some(model),
    };
    let info = client.create_session(&request).unwrap();
    assert_eq!(info.id, "ses_test0000000000000000");
    assert_eq!(info.directory(), "/w");
    let sent = requests.recv().unwrap();
    assert!(sent.starts_with("POST /api/session HTTP/1.1\r\n"), "{sent}");
    assert!(
        sent.contains("\r\nAuthorization: Basic b3BlbmNvZGU6c2VjcmV0\r\n"),
        "{sent}"
    );
    assert!(
        sent.contains("\r\nContent-Type: application/json\r\n"),
        "{sent}"
    );
    assert!(sent.ends_with(r#"{"agent":"build","id":"ses_test0000000000000000","model":{"id":"m\u003c1\u003e","providerID":"p\u0026q"}}"#), "{sent}");
}

#[test]
fn create_session_refuses_an_unknown_member_a_repeated_key_and_an_oversized_body() {
    let valid = format!(r#"{{"data":{SESSION_INFO}}}"#);
    let responses = vec![
        ok(&format!(r#"{{"data":{SESSION_INFO},"surprise":1}}"#)),
        ok(&format!(
            r#"{{"data":{SESSION_INFO},"data":{SESSION_INFO}}}"#
        )),
        ok(&format!(
            "{valid}{}{{\"tail\":true}}",
            " ".repeat(3 * valid.len())
        )),
    ];
    let options = Options {
        frame_limit: 3 * valid.len(),
        ..Options::default()
    };
    let (client, _requests) = serve(responses, options);
    for expected in ["surprise", "duplicate", "exceeds"] {
        let error = client
            .create_session(&CreateSessionRequest::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{expected}: {error}");
    }
}

#[test]
fn prompt_returns_the_receipt_and_types_a_conflict_and_refuses_a_foreign_receipt() {
    let receipt = r#"{"id":"msg_ok","sessionID":"ses_a","time":{"created":9},"type":"user","payload":{"text":"hi"},"delivery":"queue"}"#;
    let conflict = r#"{"_tag":"ConflictError","message":"id in use"}"#;
    let responses = vec![
        data(receipt),
        format!(
            "HTTP/1.1 409 Conflict\r\nContent-Length: {}\r\n\r\n{conflict}",
            conflict.len()
        ),
        data(&receipt.replace("ses_a", "ses_b")),
        data(&receipt.replace("msg_ok", "msg_other")),
    ];
    let (client, requests) = serve(responses, Options::default());
    let request = PromptRequest {
        id: "msg_ok".into(),
        text: "hi".into(),
        delivery: "queue".into(),
        ..PromptRequest::default()
    };
    let admitted = client.prompt("ses_a", &request).unwrap();
    assert_eq!(
        (
            admitted.id.as_str(),
            admitted.delivery.as_str(),
            admitted.time.created
        ),
        ("msg_ok", "queue", 9)
    );
    let sent = requests.recv().unwrap();
    assert!(
        sent.starts_with("POST /api/session/ses_a/prompt HTTP/1.1\r\n"),
        "{sent}"
    );
    assert!(
        sent.ends_with(r#"{"id":"msg_ok","text":"hi","delivery":"queue"}"#),
        "{sent}"
    );
    match client.prompt("ses_a", &request).unwrap_err() {
        Error::Native(native::Error::Api(error)) => {
            assert!(error.is_conflict() && error.status == 409)
        }
        other => panic!("{other}"),
    }
    let foreign = client.prompt("ses_a", &request).unwrap_err().to_string();
    assert_eq!(
        foreign,
        "opencode httpapi: subscription failed: admitted receipt for foreign session ses_b"
    );
    let foreign = client.prompt("ses_a", &request).unwrap_err();
    assert!(foreign
        .to_string()
        .contains("server admitted msg_other for request msg_ok"));
}

#[test]
fn session_reads_a_chunked_answer_escapes_the_path_and_refuses_a_foreign_record() {
    let info = format!(r#"{{"data":{SESSION_INFO}}}"#);
    let (head, tail) = info.split_at(10);
    let responses = vec![
        format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{head}\r\n{:x}\r\n{tail}\r\n0\r\n\r\n",
            head.len(),
            tail.len()
        ),
        ok(&info),
    ];
    let (client, requests) = serve(responses, Options::default());
    let record = client.session("ses_test0000000000000000").unwrap();
    assert_eq!(record.id, "ses_test0000000000000000");
    let sent = requests.recv().unwrap();
    assert!(
        sent.starts_with("GET /api/session/ses_test0000000000000000 HTTP/1.1\r\n"),
        "{sent}"
    );
    let foreign = client.session("ses_a/b c").unwrap_err().to_string();
    let sent = requests.recv().unwrap();
    assert!(
        sent.starts_with("GET /api/session/ses_a%2Fb%20c HTTP/1.1\r\n"),
        "{sent}"
    );
    assert_eq!(
        foreign,
        "opencode httpapi: subscription failed: session record for foreign session ses_test0000000000000000"
    );
    client.close();
    assert_eq!(client.session("ses_a").unwrap_err(), Error::Closed);
}

#[test]
fn a_chunk_larger_than_the_frame_limit_is_refused_without_waiting_for_its_end() {
    let options = Options {
        frame_limit: 64,
        ..Options::default()
    };
    let endless = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffff\r\n{}",
        " ".repeat(65)
    );
    let (client, _requests) = serve(vec![endless], options);
    let error = client.session("ses_a").unwrap_err().to_string();
    assert_eq!(
        error,
        "opencode httpapi: /api/session/ses_a response exceeds 64 bytes"
    );
}

#[test]
fn the_endpoint_path_is_cleaned_its_query_kept_and_comma_and_semicolon_escaped() {
    let (client, requests) = serve_at("/a/../b//?x=1#frag", vec![ok("{}")], Options::default());
    let _ = client.session("ses_a,b;c");
    let sent = requests.recv().unwrap();
    assert!(
        sent.starts_with("GET /b/api/session/ses_a%2Cb%3Bc?x=1 HTTP/1.1\r\n"),
        "{sent}"
    );
}

#[test]
fn event_stream_reads_frames_across_chunks_without_waiting_for_the_body_to_end() {
    let connected = r#"{"id":"evt_connected","type":"server.connected","data":{}}"#;
    let delta = r#"{"id":"evt_delta","type":"session.text.delta","data":{"sessionID":"ses_a","delta":"hi"}}"#;
    let events = format!("data: {connected}\n\ndata: {delta}\n\n");
    let (head, tail) = events.split_at(17);
    let body = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/event-stream\r\n\r\n{:x}\r\n{head}\r\n{:x}\r\n{tail}\r\n",
        head.len(),
        tail.len()
    );
    let options = Options {
        frame_limit: 100,
        ..Options::default()
    };
    let (client, requests) = serve_at("/nested?fixture=1", vec![body], options);
    let mut stream = client.event_stream(Duration::from_secs(2)).unwrap();
    let request = requests.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(request.starts_with("GET /nested/api/event?fixture=1 HTTP/1.1\r\n"));
    assert!(request.contains("\r\nAccept: text/event-stream\r\n"));
    assert_eq!(stream.next_frame().unwrap().data, connected);
    assert_eq!(stream.next_frame().unwrap().data, delta);
}

#[test]
fn event_stream_preserves_http_error_tags_above_the_sse_frame_limit() {
    let body = r#"{"_tag":"UnauthorizedError","message":"no"}"#;
    let response = format!(
        "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let options = Options {
        frame_limit: 16,
        ..Options::default()
    };
    let (client, _requests) = serve(vec![response], options);
    let timeout = Duration::from_secs(2);
    match client.event_stream(timeout).err().unwrap() {
        Error::Native(native::Error::Api(error)) => {
            assert_eq!(
                (error.status, error.tag.as_str()),
                (401, "UnauthorizedError")
            );
        }
        other => panic!("{other}"),
    }
    client.close();
    assert_eq!(client.event_stream(timeout).err().unwrap(), Error::Closed);
}

const CONNECTED: &str = r#"{"id":"evt_connected","type":"server.connected","data":{}}"#;
const SESSION_A: &str = r#"{"id":"evt_a","type":"session.renamed","durable":{"aggregateID":"ses_a","seq":1,"version":1},"data":{"sessionID":"ses_a","title":"a"}}"#;
const DELTA_A: &str =
    r#"{"id":"evt_delta","type":"session.text.delta","data":{"sessionID":"ses_a","delta":"hi"}}"#;

fn event_response(events: &[&str]) -> String {
    let body = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect::<String>();
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

#[test]
fn subscription_keeps_its_sessions_events_across_readiness_and_rejects_regression() {
    let foreign = SESSION_A.replace("ses_a", "ses_b").replace(":1,", ":9,");
    let unknown_foreign =
        r#"{"id":"evt_other","type":"session.brand.new","data":{"sessionID":"ses_b"}}"#;
    let global = r#"{"id":"evt_project","type":"project.updated","data":{"id":"p"}}"#;
    let response = event_response(&[
        SESSION_A,
        CONNECTED,
        &foreign,
        unknown_foreign,
        global,
        CONNECTED,
        DELTA_A,
        SESSION_A,
    ]);
    let (client, _requests) = serve(vec![response], Options::default());
    let mut sub = client.subscribe("ses_a", Duration::from_secs(2)).unwrap();
    let first = sub.next_event().unwrap();
    assert_eq!(
        (first.session_id.as_str(), first.id.as_str()),
        ("ses_a", "evt_a")
    );
    assert_eq!(first.durable.unwrap().seq, 1);
    assert_eq!(sub.next_event().unwrap().id, "evt_delta");
    let error = sub.next_event().unwrap_err().to_string();
    assert!(
        error.contains("non-increasing durable sequence 1 after 1"),
        "{error}"
    );
    assert_eq!(sub.next_event().unwrap_err(), Error::Closed);
}

#[test]
fn subscription_refuses_a_stream_ending_before_readiness() {
    let (client, _requests) = serve(vec![event_response(&[SESSION_A])], Options::default());
    let error = client
        .subscribe("ses_a", Duration::from_secs(2))
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("before server.connected"), "{error}");
}

#[test]
fn subscription_reports_an_unknown_event_for_its_own_session() {
    let unknown = r#"{"id":"evt_unknown","type":"session.brand.new","data":{"sessionID":"ses_a"}}"#;
    let response = event_response(&[CONNECTED, unknown]);
    let (client, _requests) = serve(vec![response], Options::default());
    let mut sub = client.subscribe("ses_a", Duration::from_secs(2)).unwrap();
    assert_eq!(
        sub.next_event().unwrap_err(),
        Error::Native(native::Error::UnsupportedType("session.brand.new".into()))
    );
}

#[test]
fn subscription_times_out_waiting_for_the_http_head() {
    let (client, _requests) = serve(vec![String::new()], Options::default());
    let error = client
        .subscribe("ses_a", Duration::from_millis(200))
        .err()
        .unwrap();
    assert!(
        matches!(&error, Error::Subscription(detail) if detail.contains("before server.connected")),
        "{error:?}"
    );
}

#[test]
fn subscription_close_interrupts_an_idle_read_after_readiness() {
    let response =
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {CONNECTED}\n\n");
    let (client, _requests) = serve(vec![response], Options::default());
    let mut sub = client.subscribe("ses_a", Duration::from_secs(2)).unwrap();
    let closer = sub.close_handle().unwrap();
    let (reading, started) = mpsc::channel();
    let (send, result) = mpsc::channel();
    let reader = thread::spawn(move || {
        reading.send(()).unwrap();
        send.send(sub.next_event().unwrap_err()).unwrap();
    });
    started.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(
        result.recv_timeout(Duration::from_millis(100)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    closer.close().unwrap();
    assert_eq!(
        result.recv_timeout(Duration::from_secs(2)).unwrap(),
        Error::Closed
    );
    reader.join().unwrap();
    closer.close().unwrap();
}

#[test]
fn native_prompt_projects_auto_and_queue_and_refuses_unsupported_input() {
    use oxap_protocol::{Message, MessageContent, MessageRole, MessageSubmitRequest};

    let mut submit = MessageSubmitRequest {
        session_id: "public-session".into(),
        messages: vec![Message {
            role: MessageRole::USER,
            content: MessageContent::from_text("hi"),
            ..Default::default()
        }],
        ..Default::default()
    };
    for (requested, busy, expected) in [
        ("", false, "steer"),
        ("auto", false, "steer"),
        ("auto", true, "queue"),
        ("queue", false, "queue"),
    ] {
        submit.delivery = requested.into();
        let receipt = format!(
            r#"{{"id":"msg_new","sessionID":"ses_a","time":{{"created":9}},"type":"user","delivery":"{expected}"}}"#
        );
        let (client, requests) = serve(vec![data(&receipt)], Options::default());
        let prompt = PromptRequest::from_submission("msg_new".into(), &submit, busy).unwrap();
        assert_eq!(client.prompt("ses_a", &prompt).unwrap().delivery, expected);
        assert!(requests
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .ends_with(&format!(
                r#"{{"id":"msg_new","text":"hi","delivery":"{expected}"}}"#
            )));
    }
    submit.delivery = "steer".into();
    assert!(PromptRequest::from_submission("msg_new".into(), &submit, false).is_err());
    submit.delivery = "auto".into();
    assert!(matches!(
        PromptRequest::from_submission("opencode-message-1".into(), &submit, false),
        Err(oxap_adapter::Error::Harness(_))
    ));
    let project = |submit: &MessageSubmitRequest| {
        PromptRequest::from_submission("msg_new".into(), submit, false)
    };
    submit.messages[0].role = MessageRole::ASSISTANT;
    assert_eq!(
        project(&submit).unwrap_err(),
        oxap_adapter::Error::UnsupportedInput
    );
    submit.messages[0].role = MessageRole::USER;
    submit.messages[0].content = serde_json::from_str(r#"[{"type":"text","text":"hi"}]"#).unwrap();
    assert_eq!(
        project(&submit).unwrap_err(),
        oxap_adapter::Error::UnsupportedInput
    );
    submit.session_id = "".into();
    assert_eq!(
        project(&submit).unwrap_err(),
        oxap_adapter::Error::InvalidSubmission
    );
    submit.session_id = "public-session".into();
    submit.messages.clear();
    assert_eq!(
        project(&submit).unwrap_err(),
        oxap_adapter::Error::InvalidSubmission
    );
}
