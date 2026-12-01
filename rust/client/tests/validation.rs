use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

use oxap_client::{AgentServiceClient, Error};
use oxap_protocol::{SessionId, SessionOpenRequest};
use oxap_serve::http::{serve_http, HttpOptions};
use oxap_serve::{Hub, Registry};

const IDLESS_FAILURE: &str = r#"{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"error.response","payload":{"error":{"code":"unknown_session","message":"nope"}}}"#;
const REVISIONLESS_CAPABILITIES: &str = r#"{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"capabilities.response","id":"c-1","payload":{}}"#;

fn raw(status: u16, body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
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
            let mut request = vec![0; length];
            reader.read_exact(&mut request).unwrap();
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body.as_bytes()).unwrap();
        }
    });
    addr.to_string()
}

fn validating(addr: &str) -> AgentServiceClient {
    AgentServiceClient::new(addr)
        .unwrap()
        .with_envelope_validation()
        .unwrap()
}

fn schema_refusal(error: Error, envelope_type: &str) {
    assert!(matches!(error, Error::Protocol(_)), "{error:?}");
    let text = error.to_string();
    assert!(
        text.contains(&format!("inbound {envelope_type} failed schema validation")),
        "{text}"
    );
}

#[test]
fn a_validating_client_opens_sessions_and_reads_failures_on_a_live_hub() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let hub = Hub::new(Registry::default_registry());
    std::thread::spawn(move || serve_http(&hub, listener, &HttpOptions::default()));
    let client = validating(&addr);

    let request = SessionOpenRequest {
        session_id: Some(SessionId::new("s-valid")),
        ..SessionOpenRequest::default()
    };
    let session = client.open("memory", request.clone()).unwrap();
    assert_eq!(session.id().as_str(), "s-valid");
    assert!(!client.capabilities("memory").unwrap().revision.is_empty());

    let refused = client.open("ghost", request).unwrap_err();
    assert_eq!(refused.code(), Some("unknown_adapter"), "{refused}");
}

#[test]
fn a_success_envelope_the_schema_refuses_fails_only_a_validating_client() {
    let addr = raw(200, REVISIONLESS_CAPABILITIES);
    let plain = AgentServiceClient::new(&addr).unwrap();
    assert_eq!(plain.capabilities("memory").unwrap().revision, "");

    let error = validating(&addr).capabilities("memory").unwrap_err();
    schema_refusal(error, "capabilities.response");
}

#[test]
fn an_error_envelope_the_schema_refuses_fails_every_call_of_a_validating_client() {
    let addr = raw(400, IDLESS_FAILURE);
    let plain = AgentServiceClient::new(&addr).unwrap();
    assert_eq!(
        plain.adapters().unwrap_err().code(),
        Some("unknown_session")
    );

    let client = validating(&addr);
    schema_refusal(client.adapters().unwrap_err(), "error.response");
    schema_refusal(client.capabilities("memory").unwrap_err(), "error.response");
    schema_refusal(
        client
            .open("memory", SessionOpenRequest::default())
            .unwrap_err(),
        "error.response",
    );
}
