use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};

use oxap_adapter::memory::{CAPABILITY_REVISION, ENDPOINT_ID};
use oxap_client::{AgentServiceClient, Error};
use oxap_protocol::{EnvelopeType, SessionOpenResponse};
use oxap_serve::http::{serve_http, HttpOptions};
use oxap_serve::{Hub, Registry};

fn hub() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let hub = Hub::new(Registry::default_registry());
    std::thread::spawn(move || serve_http(&hub, listener, &HttpOptions::default()));
    addr
}

fn stub(status: &'static str, content_type: &'static str, body: String) -> AgentServiceClient {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
            head.push(byte[0]);
        }
        let reply = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(reply.as_bytes()).unwrap();
    });
    AgentServiceClient::new(&format!("http://{addr}/")).unwrap()
}

fn server_error(error: Error) -> oxap_client::ServerError {
    match error {
        Error::Server(server) => *server,
        other => panic!("error {other}, want a server error"),
    }
}

#[test]
fn a_client_lists_adapters_and_reads_capabilities_from_a_live_hub() {
    let client = AgentServiceClient::new(&hub().to_string()).unwrap();
    let adapters = client.adapters().unwrap();
    assert_eq!(adapters.len(), 1, "{adapters:?}");
    assert_eq!(adapters[0].name, "memory");
    assert_eq!(adapters[0].error, "");
    assert_eq!(
        adapters[0].capability_revision.as_str(),
        CAPABILITY_REVISION
    );

    let capabilities = client.capabilities("memory").unwrap();
    assert_eq!(capabilities.revision, CAPABILITY_REVISION);
    assert_eq!(capabilities.descriptor.endpoint.id.as_str(), ENDPOINT_ID);

    let refused = client.capabilities("ghost").unwrap_err();
    assert_eq!(refused.code(), Some("unknown_adapter"), "{refused}");
    assert_eq!(server_error(refused).status, 404);
}

#[test]
fn a_plain_failure_is_a_server_error_without_a_code() {
    let error = stub("502 Bad Gateway", "text/plain", "upstream melted\n".into())
        .adapters()
        .unwrap_err();
    assert_eq!(error.code(), None);
    let server = server_error(error);
    assert_eq!(server.status, 502);
    assert_eq!(server.code, "");
    assert_eq!(server.message, "upstream melted");
    assert!(server.envelope.is_none());
}

#[test]
fn a_long_failure_body_is_cut_to_three_hundred_characters() {
    let error = stub("500 Internal Server Error", "text/plain", "é".repeat(400))
        .adapters()
        .unwrap_err();
    let message = server_error(error).message;
    assert_eq!(message, format!("{}…", "é".repeat(300)));
}

#[test]
fn a_response_of_another_type_is_refused() {
    let envelope = oxap_protocol::Envelope::new(
        EnvelopeType::SESSION_OPEN_RESPONSE,
        "wrong",
        &SessionOpenResponse::default(),
    )
    .unwrap();
    let error = stub(
        "200 OK",
        "application/json",
        serde_json::to_string(&envelope).unwrap(),
    )
    .capabilities("memory")
    .unwrap_err();
    assert!(matches!(error, Error::Protocol(_)), "{error:?}");
    assert!(
        error
            .to_string()
            .contains("returned session.open.response, want capabilities.response"),
        "{error}"
    );
}

#[test]
fn an_adapter_name_is_escaped_as_one_path_segment() {
    let client = AgentServiceClient::new(&hub().to_string()).unwrap();
    let refused = client.capabilities("memory?x").unwrap_err();
    assert_eq!(refused.code(), Some("unknown_adapter"), "{refused}");
}

#[test]
fn requests_go_through_the_http_client_the_caller_supplied() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
            head.push(byte[0]);
        }
        let body = r#"{"adapters":[]}"#;
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(reply.as_bytes()).unwrap();
        String::from_utf8(head).unwrap().to_ascii_lowercase()
    });
    let http = reqwest::blocking::Client::builder()
        .user_agent("caller-built/1")
        .no_proxy()
        .build()
        .unwrap();
    let client = AgentServiceClient::new(&addr.to_string())
        .unwrap()
        .with_http_client(http);
    assert!(client.adapters().unwrap().is_empty());
    assert!(server
        .join()
        .unwrap()
        .contains("user-agent: caller-built/1"));
}
