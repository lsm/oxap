use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread::{self, JoinHandle};

use oxap_auth::copilot::CopilotTransport;
use oxap_auth::{HttpTransport, TokenTransport};

#[path = "../examples/loopback/transport.rs"]
mod loopback;

struct Seen {
    request_line: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

fn stub(status: u16, reply: String) -> (String, JoinHandle<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
        let mut headers = Vec::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            let (name, value) = line.split_once(':').unwrap();
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
        let length = headers
            .iter()
            .find(|(name, _)| name == "content-length")
            .map_or(0, |(_, value)| value.parse::<usize>().unwrap());
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
            reply.len()
        )
        .unwrap();
        Seen {
            request_line: request_line.trim_end().to_string(),
            headers,
            body: String::from_utf8(body).unwrap(),
        }
    });
    (base, handle)
}

fn token_post(url: &str, content_type: &str, body: &str) -> std::io::Result<(u16, String)> {
    TokenTransport::post(&HttpTransport::new()?, url, content_type, body)
}

#[test]
fn an_anthropic_login_exchanges_the_user_code_over_loopback_http() {
    let (base, server) = stub(
        200,
        r#"{"access_token":"stub-access","refresh_token":"stub-refresh"}"#.to_owned(),
    );
    let port = reqwest::Url::parse(&base).unwrap().port().unwrap();
    let transport = loopback::LoopbackTransport::new(port).unwrap();
    let tokens = oxap_auth::anthropic::login_pasted(&transport, |url| {
        assert!(url.starts_with("https://claude.ai/oauth/authorize?"));
        "stub-code#stub-state".to_owned()
    })
    .unwrap_or_else(|error| panic!("login did not reach {base}: {error}"));
    let seen = server.join().unwrap();
    assert_eq!(seen.request_line, "POST /v1/oauth/token HTTP/1.1");
    let body: serde_json::Value = serde_json::from_str(&seen.body).unwrap();
    assert_eq!(body["grant_type"], "authorization_code");
    assert_eq!(body["code"], "stub-code");
    assert_eq!(body["state"], "stub-state");
    assert_eq!(tokens.access, "stub-access");
    assert_eq!(tokens.refresh, "stub-refresh");
}

#[test]
fn token_post_sends_the_body_with_its_content_type_and_returns_the_reply() {
    let (base, server) = stub(200, r#"{"access_token":"a"}"#.to_string());
    let reply = token_post(
        &format!("{base}/oauth/token"),
        "application/x-www-form-urlencoded",
        "grant_type=refresh_token&refresh_token=r",
    )
    .unwrap();
    let seen = server.join().unwrap();
    assert_eq!(reply, (200, r#"{"access_token":"a"}"#.to_string()));
    assert_eq!(seen.request_line, "POST /oauth/token HTTP/1.1");
    assert_eq!(
        seen.header("content-type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(seen.header("accept"), Some("application/json"));
    assert_eq!(seen.body, "grant_type=refresh_token&refresh_token=r");
}

#[test]
fn an_error_status_is_returned_with_its_body_rather_than_failing_the_request() {
    let (base, server) = stub(400, r#"{"error":"invalid_grant"}"#.to_string());
    let reply = token_post(&format!("{base}/token"), "application/json", "{}").unwrap();
    server.join().unwrap();
    assert_eq!(reply, (400, r#"{"error":"invalid_grant"}"#.to_string()));
}

#[test]
fn copilot_post_and_get_carry_every_given_header() {
    let (base, server) = stub(200, "{}".to_string());
    let transport = HttpTransport::new().unwrap();
    CopilotTransport::post(
        &transport,
        &format!("{base}/login/device/code"),
        &[
            ("accept", "application/json"),
            ("content-type", "application/x-www-form-urlencoded"),
        ],
        "client_id=c&scope=read%3Auser",
    )
    .unwrap();
    let seen = server.join().unwrap();
    assert_eq!(seen.request_line, "POST /login/device/code HTTP/1.1");
    assert_eq!(
        seen.header("content-type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(seen.body, "client_id=c&scope=read%3Auser");

    let (base, server) = stub(200, r#"{"token":"t"}"#.to_string());
    let reply = transport
        .get(
            &format!("{base}/copilot_internal/v2/token"),
            &[
                ("authorization", "Bearer gh"),
                ("user-agent", "GitHubCopilotChat/0.35.0"),
            ],
        )
        .unwrap();
    let seen = server.join().unwrap();
    assert_eq!(reply, (200, r#"{"token":"t"}"#.to_string()));
    assert_eq!(seen.request_line, "GET /copilot_internal/v2/token HTTP/1.1");
    assert_eq!(seen.header("authorization"), Some("Bearer gh"));
    assert_eq!(seen.header("user-agent"), Some("GitHubCopilotChat/0.35.0"));
}

#[test]
fn a_reply_larger_than_eight_kib_is_refused() {
    let (base, server) = stub(200, "x".repeat(8193));
    let error = token_post(&format!("{base}/token"), "application/json", "{}").unwrap_err();
    server.join().unwrap();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn an_unreachable_endpoint_is_a_transport_error() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    assert!(token_post(&format!("{base}/token"), "application/json", "{}").is_err());
}
