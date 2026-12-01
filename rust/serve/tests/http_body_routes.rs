use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};

use futures::executor::block_on;
use oxap_protocol::{
    Envelope, EnvelopeType, Message, MessageContent, MessageRole, MessageSubmitRequest,
    RequestedDeliveryMode, RunCancelRequest,
};
use oxap_serve::http::{serve_http, HttpOptions};
use oxap_serve::{Hub, Registry};
use serde_json::Value;

fn started() -> (Hub, SocketAddr) {
    let hub = Hub::new(Registry::default_registry());
    block_on(hub.open(
        "memory",
        oxap_adapter::OpenRequest {
            session_id: "s".into(),
            ..oxap_adapter::OpenRequest::default()
        },
    ))
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let served = hub.clone();
    std::thread::spawn(move || serve_http(&served, listener, &HttpOptions::default()));
    (hub, addr)
}

struct Reply {
    status: u16,
    headers: String,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

fn send(addr: SocketAddr, raw: &[u8]) -> Reply {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    stream.write_all(raw).unwrap();
    let mut out = Vec::new();
    stream.read_to_end(&mut out).unwrap();
    let split = out
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap();
    let headers = String::from_utf8(out[..split].to_vec()).unwrap();
    Reply {
        status: headers[9..12].parse().unwrap(),
        headers,
        body: out[split + 4..].to_vec(),
    }
}

fn post(addr: SocketAddr, path: &str, media: &str, body: &str) -> Reply {
    send(
        addr,
        format!(
            "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: {media}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
}

fn submit(session: &str) -> String {
    let mut envelope = Envelope::new(
        EnvelopeType::SESSION_MESSAGE_SUBMIT_REQUEST,
        "submit-1",
        &MessageSubmitRequest {
            session_id: session.into(),
            delivery: RequestedDeliveryMode::AUTO,
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text("run"),
                ..Message::default()
            }],
            ..MessageSubmitRequest::default()
        },
    )
    .unwrap();
    envelope.session_id = Some(session.into());
    serde_json::to_string(&envelope).unwrap()
}

#[test]
fn a_submit_answers_its_admission_and_a_cancel_and_close_settle_the_session() {
    let (_, addr) = started();
    let admitted = post(addr, "/sessions/s/submit", "application/json", &submit("s"));
    assert_eq!(
        admitted.status,
        200,
        "{}",
        String::from_utf8_lossy(&admitted.body)
    );
    let response = admitted.json();
    assert_eq!(response["type"], "session.message.submit.response");
    assert_eq!(response["in_reply_to"], "submit-1");
    let run = response["run_id"].as_str().unwrap().to_owned();
    let busy = post(addr, "/sessions/s/close", "application/json", "");
    assert_eq!(busy.status, 409, "{}", String::from_utf8_lossy(&busy.body));
    assert_eq!(busy.json()["payload"]["error"]["code"], "run_active");
    let mut cancel = Envelope::new(
        EnvelopeType::RUN_CANCEL_REQUEST,
        "cancel-1",
        &RunCancelRequest {
            session_id: "s".into(),
            run_id: run.as_str().into(),
            ..RunCancelRequest::default()
        },
    )
    .unwrap();
    cancel.session_id = Some("s".into());
    cancel.run_id = Some(run.as_str().into());
    let cancelled = post(
        addr,
        "/sessions/s/cancel",
        "application/json; charset=utf-8",
        &serde_json::to_string(&cancel).unwrap(),
    );
    assert_eq!(
        cancelled.status,
        200,
        "{}",
        String::from_utf8_lossy(&cancelled.body)
    );
    assert_eq!(cancelled.json()["type"], "run.cancel.response");
    std::thread::sleep(std::time::Duration::from_millis(100));
    let closed = send(
        addr,
        format!("POST /sessions/s/close HTTP/1.1\r\nHost: {addr}\r\n\r\n").as_bytes(),
    );
    assert_eq!(
        closed.status,
        204,
        "{}",
        String::from_utf8_lossy(&closed.body)
    );
    assert!(closed.body.is_empty());
    assert!(!closed.headers.contains("Content-Length"));
    let again = post(addr, "/sessions/s/close", "application/json", "");
    assert_eq!(again.status, 404);
}

#[test]
fn a_body_route_gates_its_media_then_its_size_then_its_json() {
    let (_, addr) = started();
    let media = post(addr, "/sessions/s/submit", "text/plain", &submit("s"));
    assert_eq!(media.status, 415);
    assert_eq!(
        media.json()["payload"]["error"]["code"],
        "unsupported_media_type"
    );
    let large = send(
        addr,
        format!(
            "POST /sessions/s/submit HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: 20000000\r\n\r\n"
        )
        .as_bytes(),
    );
    assert_eq!(large.status, 413);
    assert_eq!(
        large.json()["payload"]["error"]["code"],
        "request_too_large"
    );
    let malformed = post(addr, "/sessions/s/submit", "application/json", "{not json");
    assert_eq!(malformed.status, 400);
    assert_eq!(
        malformed.json()["payload"]["error"]["code"],
        "malformed_json"
    );
}

#[test]
fn a_refusal_after_the_body_is_read_replies_to_the_request_envelope() {
    let (_, addr) = started();
    let mismatched = post(addr, "/sessions/s/cancel", "application/json", &submit("s"));
    assert_eq!(mismatched.status, 400);
    let envelope = mismatched.json();
    assert_eq!(envelope["payload"]["error"]["code"], "type_mismatch");
    assert_eq!(envelope["in_reply_to"], "submit-1");
    let unknown = post(
        addr,
        "/sessions/ghost/submit",
        "application/json",
        &submit("ghost"),
    );
    assert_eq!(unknown.status, 404);
    let envelope = unknown.json();
    assert_eq!(envelope["payload"]["error"]["code"], "unknown_session");
    assert_eq!(envelope["in_reply_to"], "submit-1");
    assert_eq!(envelope["session_id"], "ghost");
}

#[test]
fn a_chunked_body_is_served_as_if_it_had_declared_its_length() {
    let (_, addr) = started();
    let body = submit("s");
    let (first, second) = body.split_at(body.len() / 2);
    let raw = format!(
        "POST /sessions/s/submit HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{first}\r\n{:x};ext=1\r\n{second}\r\n0\r\n\r\n",
        first.len(),
        second.len()
    );
    let admitted = send(addr, raw.as_bytes());
    assert_eq!(
        admitted.status,
        200,
        "{}",
        String::from_utf8_lossy(&admitted.body)
    );
    assert_eq!(admitted.json()["type"], "session.message.submit.response");
}

#[test]
fn chunk_sizes_that_overflow_their_sum_are_refused_as_too_large() {
    let (_, addr) = started();
    let raw = format!(
        "POST /sessions/s/submit HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n1\r\nA\r\nffffffffffffffff\r\n"
    );
    let refused = send(addr, raw.as_bytes());
    assert_eq!(refused.status, 413);
}

#[test]
fn a_retired_request_with_an_id_is_refused_unsupported_version_in_the_current_envelope_and_without_one_falls_to_the_schema(
) {
    let (_, addr) = started();
    let refused = post(
        addr,
        "/sessions/s/submit",
        "application/json",
        r#"{"protocol":"open-agent-protocol","version":"0.1","type":"session.message.submit.request","id":"old-1","payload":{}}"#,
    );
    assert_eq!(refused.status, 400);
    assert!(
        refused.headers.contains("application/json"),
        "{}",
        refused.headers
    );
    let envelope = refused.json();
    assert_eq!(envelope["protocol"], "oxap");
    assert_eq!(envelope["version"], "0.2");
    assert_eq!(envelope["profile"], "oxap.agent-control-core");
    assert_eq!(envelope["type"], "error.response");
    assert_ne!(envelope["id"], "old-1");
    assert_eq!(envelope["in_reply_to"], "old-1");
    assert_eq!(envelope["payload"]["error"]["code"], "unsupported_version");
    let unnamed = post(
        addr,
        "/sessions/s/submit",
        "application/json",
        r#"{"protocol":"open-agent-protocol","version":"0.1","type":"session.message.submit.request","payload":{}}"#,
    );
    assert_eq!(unnamed.status, 400);
    assert_eq!(unnamed.json()["payload"]["error"]["code"], "schema_invalid");
}

#[test]
fn a_media_parameter_list_go_refuses_is_refused_415_and_one_it_accepts_is_served() {
    let (_, addr) = started();
    for media in [
        "application/json; charset",
        "application/json;;",
        "application/json; ;",
        "application/json; x=\"unterminated",
        "application/json; charset=\"utf-8\" junk; x=1",
        "application/json; a=1; a=2",
    ] {
        let refused = post(addr, "/sessions/s/settings", media, "{}");
        assert_eq!(refused.status, 415, "{media}");
    }
    for media in [
        "application/json;",
        "Application/JSON; charset=\"utf-8\"",
        "application/json ; charset=utf-8 ; q=1",
        "application/json; a=1; A=1",
        "application/json; a=1; a=\"1\"",
    ] {
        let served = post(addr, "/sessions/s/settings", media, "{}");
        assert_ne!(served.status, 415, "{media}");
    }
}

#[test]
fn ambiguous_or_unreadable_body_framing_is_a_plain_400() {
    let (_, addr) = started();
    let head = send(
        addr,
        format!("HEAD /adapters HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n").as_bytes(),
    );
    assert_eq!(head.status, 400);
    assert!(head.body.is_empty());
    for framing in [
        "Transfer-Encoding: chunked\r\nContent-Length: 5\r\n",
        "Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n",
        "Content-Length: 2\r\nContent-Length: 9999\r\n",
        "Content-Length: two\r\n",
        "Transfer-Encoding: gzip, chunked\r\n",
    ] {
        let raw = format!(
            "POST /sessions/s/submit HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n{framing}\r\n0\r\n\r\n"
        );
        let refused = send(addr, raw.as_bytes());
        assert_eq!(refused.status, 400, "{framing}");
        assert_eq!(refused.body, b"400 Bad Request\n");
    }
}

#[test]
fn the_catalog_routes_answer_the_sessions_tools_and_models() {
    let (_, addr) = started();
    let get = |path: &str| {
        send(
            addr,
            format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n\r\n").as_bytes(),
        )
    };
    let tools = get("/sessions/s/tools?allow_degraded=x");
    assert_eq!(
        tools.status,
        200,
        "{}",
        String::from_utf8_lossy(&tools.body)
    );
    assert_eq!(tools.json()["type"], "action.tools.list.response");
    let models = get("/sessions/s/models");
    assert_eq!(models.json()["type"], "models.response");
    assert_eq!(get("/sessions/ghost/models").status, 404);
}

#[test]
fn a_refusal_of_a_cancel_carries_the_run_its_payload_names() {
    let (_, addr) = started();
    let cancel = Envelope::new(
        EnvelopeType::RUN_CANCEL_REQUEST,
        "cancel-1",
        &RunCancelRequest {
            session_id: "s".into(),
            run_id: "ghost-run".into(),
            ..RunCancelRequest::default()
        },
    )
    .unwrap();
    let refused = post(
        addr,
        "/sessions/s/cancel",
        "application/json",
        &serde_json::to_string(&cancel).unwrap(),
    );
    let envelope = refused.json();
    assert_eq!(envelope["in_reply_to"], "cancel-1");
    assert_eq!(envelope["run_id"], "ghost-run");
}

#[test]
fn chunked_framing_padded_past_its_free_overhead_is_refused() {
    let (_, addr) = started();
    let padding = "x".repeat(200);
    let chunks: String = (0..100)
        .map(|_| format!("1;pad={padding}\r\n{{\r\n"))
        .collect();
    let raw = format!(
        "POST /sessions/s/submit HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n{chunks}0\r\n\r\n"
    );
    let refused = send(addr, raw.as_bytes());
    assert_eq!(
        refused.status,
        400,
        "{}",
        String::from_utf8_lossy(&refused.body)
    );
    assert_eq!(refused.json()["payload"]["error"]["code"], "request_read");
}
