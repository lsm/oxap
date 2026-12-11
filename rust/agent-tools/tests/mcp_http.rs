#![cfg(unix)]

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use oxap_provider::{ContentPart, ToolCall};
use oxap_tools::mcp::bridge::Bridge;
use oxap_tools::mcp::Error;
use oxap_tools::mcp_http::{call, notify, Call, Method, Reply};
use serde_json::{json, Value};

const WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
struct Seen {
    head: String,
    body: String,
}

impl Seen {
    fn has(&self, line: &str) -> bool {
        self.head.lines().any(|candidate| candidate == line)
    }
}

fn serve(
    handler: impl Fn(&Seen, &mut TcpStream) + Send + Sync + 'static,
) -> (String, mpsc::Receiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let (sender, receiver) = mpsc::channel();
    let handler = Arc::new(handler);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let sender = sender.clone();
            let handler = handler.clone();
            thread::spawn(move || {
                let seen = read_request(&mut stream);
                let _ = sender.send(seen.clone());
                handler(&seen, &mut stream);
            });
        }
    });
    (url, receiver)
}

fn read_request(stream: &mut TcpStream) -> Seen {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let read = stream.read(&mut buffer).unwrap_or(0);
        data.extend_from_slice(&buffer[..read]);
        let text = String::from_utf8_lossy(&data).to_string();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let head = head.to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .map_or(0, |value| value.trim().parse::<usize>().unwrap());
            if body.len() >= length || read == 0 {
                return Seen {
                    head,
                    body: body.to_string(),
                };
            }
        } else if read == 0 {
            return Seen {
                head: text,
                body: String::new(),
            };
        }
    }
}

fn respond(stream: &mut TcpStream, status: &str, headers: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn stream_head(stream: &mut TcpStream, headers: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n{headers}Connection: close\r\n\r\n"
    );
    let _ = stream.flush();
}

fn event(stream: &mut TcpStream, data: &Value) {
    let _ = write!(stream, "data: {data}\n\n");
    let _ = stream.flush();
}

fn request(url: &str, id: u64) -> Call {
    Call {
        url: url.to_string(),
        body: Some(json!({"jsonrpc": "2.0", "id": id, "method": "tools/list"}).to_string()),
        id: Some(id),
        ..Call::default()
    }
}

fn never() -> bool {
    false
}

#[test]
fn bridge_discovers_calls_and_closes_an_http_session() {
    let (url, seen) = serve(|request, stream| {
        if request.head.starts_with("delete ") {
            respond(stream, "204 No Content", "", "");
            return;
        }
        let message: Value = serde_json::from_str(&request.body).unwrap();
        let result = match message["method"].as_str().unwrap() {
            "initialize" => json!({"protocolVersion": "2025-03-26", "capabilities": {}}),
            "notifications/initialized" => {
                respond(stream, "202 Accepted", "", "");
                return;
            }
            "tools/list" => json!({"tools": [{"name": "echo"}]}),
            "tools/call" => {
                json!({"content": [{"type": "text", "text": message["params"]["arguments"]["text"]}]})
            }
            other => panic!("unexpected method: {other}"),
        };
        let body = json!({"jsonrpc": "2.0", "id": message["id"], "result": result}).to_string();
        if message["method"] == "tools/call" {
            respond(
                stream,
                "200 OK",
                "Content-Type: text/event-stream\r\n",
                &format!("data: {body}\n\n"),
            );
        } else {
            respond(
                stream,
                "200 OK",
                "Content-Type: application/json\r\nMcp-Session-Id: bridge-session\r\n",
                &body,
            );
        }
    });
    let home = tempfile::tempdir().unwrap();
    let service = format!(
        "oxap-http-test-{}",
        home.path().file_name().unwrap().to_string_lossy()
    );
    let mut bridge = Bridge::with_oauth_store(home.path().into(), service);
    bridge
        .load_config_json(&json!([{"name": "remote", "endpoint": url}]).to_string())
        .unwrap();
    bridge.set_headers("remote", vec![("X-Bridge".into(), "yes".into())]);
    bridge.discover().unwrap();
    let result = bridge
        .call(
            &ToolCall {
                id: "call-1".into(),
                name: "mcp_remote_echo".into(),
                arguments: json!({"text": "hello"}).to_string(),
                thought_signature: None,
            },
            &|| false,
        )
        .unwrap();
    assert!(matches!(&result.parts[..], [ContentPart::Text(part)] if part.text == "hello"));
    drop(bridge);
    let requests: Vec<_> = (0..5).map(|_| seen.recv_timeout(WAIT).unwrap()).collect();
    let initialize: Value = serde_json::from_str(&requests[0].body).unwrap();
    assert_eq!(initialize["params"]["protocolVersion"], "2025-03-26");
    assert!(!requests[0].head.contains("mcp-protocol-version"));
    for request in &requests[1..] {
        assert!(request.has("mcp-session-id: bridge-session"));
        assert!(request.has("mcp-protocol-version: 2025-03-26"));
    }
    assert!(requests.iter().all(|request| request.has("x-bridge: yes")));
    assert!(requests
        .iter()
        .all(|request| !request.head.contains("authorization:")));
    assert!(requests[4].head.starts_with("delete "));
}

#[test]
fn a_json_reply_returns_its_body_and_the_session_the_server_named() {
    let (url, seen) = serve(|_, stream| {
        respond(
            stream,
            "200 OK",
            "Content-Type: application/json\r\nMcp-Session-Id: s-2\r\n",
            r#"{"jsonrpc":"2.0","id":3,"result":{"ok":true}}"#,
        )
    });
    let reply = call(
        Call {
            session: Some("s-1".into()),
            initialized: true,
            access: Some("token".into()),
            headers: vec![("X-Team".into(), "blue".into())],
            ..request(&url, 3)
        },
        Some(WAIT),
        &never,
    )
    .unwrap();
    assert_eq!(
        reply,
        Reply {
            body: r#"{"jsonrpc":"2.0","id":3,"result":{"ok":true}}"#.into(),
            session: Some("s-2".into()),
            challenge: None,
            unauthorized: false,
        }
    );
    let sent = seen.recv_timeout(WAIT).unwrap();
    for line in [
        "post /mcp http/1.1",
        "accept: application/json, text/event-stream",
        "content-type: application/json",
        "mcp-session-id: s-1",
        "mcp-protocol-version: 2025-03-26",
        "x-team: blue",
        "authorization: bearer token",
    ] {
        assert!(sent.has(line), "{line:?} missing from {}", sent.head);
    }
    assert_eq!(
        serde_json::from_str::<Value>(&sent.body).unwrap()["method"],
        "tools/list"
    );
}

#[test]
fn a_session_not_yet_initialized_sends_no_protocol_version_or_session() {
    let (url, seen) = serve(|_, stream| {
        respond(
            stream,
            "200 OK",
            "Content-Type: application/json\r\n",
            r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
        )
    });
    call(request(&url, 1), Some(WAIT), &never).unwrap();
    let sent = seen.recv_timeout(WAIT).unwrap();
    assert!(!sent.head.contains("mcp-protocol-version"), "{}", sent.head);
    assert!(!sent.head.contains("mcp-session-id"), "{}", sent.head);
}

#[test]
fn a_json_reply_for_another_request_is_an_invalid_response() {
    let (url, _seen) = serve(|_, stream| {
        respond(
            stream,
            "200 OK",
            "Content-Type: application/json\r\n",
            r#"{"jsonrpc":"2.0","id":4,"result":{}}"#,
        )
    });
    let failure = call(request(&url, 3), Some(WAIT), &never).unwrap_err();
    assert!(matches!(failure, Error::InvalidResponse), "{failure:?}");
}

#[test]
fn an_unauthorized_reply_carries_the_servers_challenge_back() {
    let (url, _seen) = serve(|_, stream| {
        respond(
            stream,
            "401 Unauthorized",
            "WWW-Authenticate: Bearer resource_metadata=\"https://example.test/meta\"\r\n",
            "",
        )
    });
    let reply = call(request(&url, 3), Some(WAIT), &never).unwrap();
    assert_eq!(
        reply,
        Reply {
            body: String::new(),
            session: None,
            challenge: Some("Bearer resource_metadata=\"https://example.test/meta\"".into()),
            unauthorized: true,
        }
    );
}

#[test]
fn a_rejected_access_token_comes_back_unauthorized_without_a_challenge() {
    let (url, _seen) = serve(|_, stream| respond(stream, "401 Unauthorized", "", ""));
    let reply = call(
        Call {
            access: Some("stale".into()),
            ..request(&url, 3)
        },
        Some(WAIT),
        &never,
    )
    .unwrap();
    assert!(reply.unauthorized);
    assert_eq!(reply.challenge, None);
}

#[test]
fn a_failing_status_is_an_http_failure() {
    for status in ["401 Unauthorized", "500 Internal Server Error"] {
        let (url, _seen) = serve(move |_, stream| respond(stream, status, "", ""));
        let failure = call(request(&url, 3), Some(WAIT), &never).unwrap_err();
        assert!(
            matches!(failure, Error::HttpFailure),
            "{status}: {failure:?}"
        );
    }
}

#[test]
fn a_notification_returns_no_body_and_keeps_the_named_session() {
    let (url, _seen) =
        serve(|_, stream| respond(stream, "202 Accepted", "Mcp-Session-Id: s-5\r\n", ""));
    let reply = call(
        Call {
            id: None,
            ..request(&url, 3)
        },
        Some(WAIT),
        &never,
    )
    .unwrap();
    assert_eq!(reply.body, "");
    assert_eq!(reply.session.as_deref(), Some("s-5"));
}

#[test]
fn a_delete_sends_no_body() {
    let (url, seen) = serve(|_, stream| respond(stream, "200 OK", "", ""));
    call(
        Call {
            url,
            method: Method::Delete,
            session: Some("s-1".into()),
            ..Call::default()
        },
        Some(WAIT),
        &never,
    )
    .unwrap();
    let sent = seen.recv_timeout(WAIT).unwrap();
    assert!(sent.has("delete /mcp http/1.1"), "{}", sent.head);
    assert!(sent.has("mcp-session-id: s-1"), "{}", sent.head);
    assert_eq!(sent.body, "");
}

#[test]
fn a_server_that_never_answers_times_out() {
    let (url, _seen) = serve(|_, _| thread::sleep(WAIT));
    let started = Instant::now();
    let failure = call(request(&url, 3), Some(Duration::from_millis(300)), &never).unwrap_err();
    assert!(matches!(failure, Error::Timeout), "{failure:?}");
    assert!(started.elapsed() < WAIT);
}

#[test]
fn a_timed_out_call_closes_its_connection_by_its_deadline() {
    let (closed, closes) = mpsc::channel();
    let (url, _seen) = serve(move |_, stream| {
        stream.set_read_timeout(Some(WAIT)).unwrap();
        let started = Instant::now();
        let mut byte = [0u8; 1];
        let read = stream.read(&mut byte);
        let _ = closed.send((read.map_err(|error| error.kind()), started.elapsed()));
    });
    let failure = call(request(&url, 3), Some(Duration::from_millis(300)), &never).unwrap_err();
    assert!(matches!(failure, Error::Timeout), "{failure:?}");
    let (read, waited) = closes.recv_timeout(WAIT * 2).unwrap();
    assert_eq!(read, Ok(0));
    assert!(waited < WAIT, "{waited:?}");
}

#[test]
fn cancelling_a_call_in_flight_returns_cancelled() {
    let (url, seen) = serve(|_, _| thread::sleep(WAIT));
    let cancelled = Arc::new(AtomicBool::new(false));
    let canceller = {
        let cancelled = cancelled.clone();
        thread::spawn(move || {
            seen.recv_timeout(WAIT).unwrap();
            cancelled.store(true, Ordering::SeqCst);
        })
    };
    let started = Instant::now();
    let failure = call(request(&url, 3), Some(WAIT), &|| {
        cancelled.load(Ordering::SeqCst)
    })
    .unwrap_err();
    canceller.join().unwrap();
    assert!(matches!(failure, Error::Cancelled), "{failure:?}");
    assert!(started.elapsed() < WAIT);
}

#[test]
fn a_call_already_cancelled_sends_nothing() {
    let (url, seen) = serve(|_, stream| respond(stream, "200 OK", "", ""));
    let failure = call(request(&url, 3), Some(WAIT), &|| true).unwrap_err();
    assert!(matches!(failure, Error::Cancelled), "{failure:?}");
    assert!(seen.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn a_streamed_reply_answers_the_servers_requests_and_returns_only_its_own_response() {
    let (answered, answers) = mpsc::channel::<()>();
    let answers = Mutex::new(answers);
    let (returned, returns) = mpsc::channel();
    let returns = Mutex::new(returns);
    let (url, seen) = serve(move |sent, stream| {
        if sent.body.contains("tools/list") {
            stream_head(stream, "Mcp-Session-Id: s-9\r\n");
            write!(stream, ": keepalive\r\n\r\n").unwrap();
            event(
                stream,
                &json!({"jsonrpc": "2.0", "id": 7, "result": {"other": true}}),
            );
            event(
                stream,
                &json!({"jsonrpc": "2.0", "id": 99, "method": "ping"}),
            );
            event(
                stream,
                &json!({"jsonrpc": "2.0", "id": 100, "method": "roots/list"}),
            );
            let answers = answers.lock().unwrap();
            answers.recv_timeout(WAIT).unwrap();
            answers.recv_timeout(WAIT).unwrap();
            event(
                stream,
                &json!({"jsonrpc": "2.0", "id": 3, "result": {"done": true}}),
            );
            returns.lock().unwrap().recv_timeout(WAIT * 2).unwrap();
        } else {
            respond(stream, "202 Accepted", "", "");
            answered.send(()).unwrap();
        }
    });
    let reply = call(
        Call {
            initialized: true,
            headers: vec![("X-Stream".into(), "fixture".into())],
            ..request(&url, 3)
        },
        Some(WAIT),
        &never,
    );
    returned.send(()).unwrap();
    let reply = reply.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&reply.body).unwrap(),
        json!({"jsonrpc": "2.0", "id": 3, "result": {"done": true}})
    );
    assert_eq!(reply.session.as_deref(), Some("s-9"));
    let sent: Vec<Seen> = (0..3).map(|_| seen.recv_timeout(WAIT).unwrap()).collect();
    let answer = |id: u64| {
        let found = sent
            .iter()
            .find(|seen| {
                serde_json::from_str::<Value>(&seen.body)
                    .is_ok_and(|body| body["id"] == id && body.get("method").is_none())
            })
            .unwrap_or_else(|| panic!("no answer to {id}"));
        assert!(found.has("mcp-session-id: s-9"), "{}", found.head);
        assert!(
            found.has("mcp-protocol-version: 2025-03-26"),
            "{}",
            found.head
        );
        assert!(found.has("x-stream: fixture"), "{}", found.head);
        serde_json::from_str::<Value>(&found.body).unwrap()
    };
    assert_eq!(
        answer(99),
        json!({"jsonrpc": "2.0", "id": 99, "result": {}})
    );
    assert_eq!(
        answer(100),
        json!({"jsonrpc": "2.0", "id": 100, "error": {"code": -32601, "message": "Method not found"}})
    );
}

#[test]
fn a_stream_that_ends_before_answering_is_reported_closed() {
    let (url, _seen) = serve(|_, stream| {
        stream_head(stream, "");
        event(stream, &json!({"jsonrpc": "2.0", "id": 7, "result": {}}));
    });
    let failure = call(request(&url, 3), Some(WAIT), &never).unwrap_err();
    assert!(matches!(failure, Error::Closed), "{failure:?}");
}

#[test]
fn notify_returns_before_the_server_responds() {
    let (returned, returns) = mpsc::channel();
    let returns = Mutex::new(returns);
    let (url, seen) = serve(move |_, stream| {
        returns.lock().unwrap().recv_timeout(WAIT).unwrap();
        respond(stream, "202 Accepted", "", "");
    });
    let started = Instant::now();
    notify(Call {
        url,
        body: Some(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string()),
        ..Call::default()
    });
    returned.send(()).unwrap();
    assert!(started.elapsed() < WAIT);
    let sent = seen.recv_timeout(WAIT).unwrap();
    assert!(sent.has("post /mcp http/1.1"), "{}", sent.head);
    assert_eq!(
        serde_json::from_str::<Value>(&sent.body).unwrap(),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
    );
}

#[test]
fn a_cancelled_stream_answers_nothing_more_and_closes() {
    let (written, writes) = mpsc::channel();
    let (ready, reading) = mpsc::channel();
    let (go, goes) = mpsc::channel::<()>();
    let goes = Mutex::new(goes);
    let (url, seen) = serve(move |sent, stream| {
        if !sent.body.contains("tools/list") {
            respond(stream, "202 Accepted", "", "");
            return;
        }
        stream.set_read_timeout(Some(WAIT)).unwrap();
        stream_head(stream, "");
        ready.send(()).unwrap();
        goes.lock().unwrap().recv_timeout(WAIT).unwrap();
        event(
            stream,
            &json!({"jsonrpc": "2.0", "id": 99, "method": "ping"}),
        );
        let mut byte = [0u8; 1];
        let _ = written.send(stream.read(&mut byte).map_err(|error| error.kind()));
    });
    let cancelled = Arc::new(AtomicBool::new(false));
    let canceller = {
        let cancelled = cancelled.clone();
        thread::spawn(move || {
            seen.recv_timeout(WAIT).unwrap();
            reading.recv_timeout(WAIT).unwrap();
            cancelled.store(true, Ordering::SeqCst);
            seen
        })
    };
    let failure = call(request(&url, 3), None, &|| cancelled.load(Ordering::SeqCst)).unwrap_err();
    assert!(matches!(failure, Error::Cancelled), "{failure:?}");
    let seen = canceller.join().unwrap();
    go.send(()).unwrap();
    let closed = writes.recv_timeout(WAIT * 2).unwrap();
    assert!(
        matches!(closed, Ok(0) | Err(ErrorKind::ConnectionReset)),
        "{closed:?}"
    );
    assert!(seen.recv_timeout(Duration::from_millis(300)).is_err());
}
