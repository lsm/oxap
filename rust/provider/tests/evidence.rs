use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use oxap_provider::{run_evidence, EvidenceClass, Preset, Wire};

const TIMEOUT: Duration = Duration::from_secs(5);

struct Seen {
    head: String,
    body: String,
}

fn serve(response: String) -> (String, mpsc::Receiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut data = Vec::new();
        let mut buffer = [0; 4096];
        let seen = loop {
            let read = stream.read(&mut buffer).unwrap_or(0);
            data.extend_from_slice(&buffer[..read]);
            let text = String::from_utf8_lossy(&data).to_string();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length = head
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if body.len() >= length || read == 0 {
                    break Seen {
                        head: head.to_string(),
                        body: body.to_string(),
                    };
                }
            } else if read == 0 {
                break Seen {
                    head: text,
                    body: String::new(),
                };
            }
        };
        let _ = stream.write_all(response.as_bytes());
        let _ = sender.send(seen);
    });
    (base, receiver)
}

fn reply(status: &str, content_type: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn preset(base_url: &str, wire: Wire, path: &str) -> Preset {
    Preset {
        id: "fixture".into(),
        wire,
        base_url: base_url.into(),
        path: path.into(),
        model: "fixture-model".into(),
        evidence_class: EvidenceClass::CompatibilityCandidate,
        source_url: String::new(),
        qualification: String::new(),
    }
}

#[test]
fn each_wire_posts_a_streamed_request_with_its_credential_header_and_reads_completion() {
    let cases = [
        (Wire::OpenAiResponses, "/responses", "event: response.created\ndata: {\"type\":\"response.created\"}\n\nevent: response.completed\ndata: {\"type\":\"response.completed\"}\n\n", "authorization: bearer fixture-key", "response.completed"),
        (Wire::AnthropicMessages, "/v1/messages", "event: message_start\ndata: {\"type\":\"message_start\"}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n", "x-api-key: fixture-key", "message_stop"),
        (Wire::OpenAiChat, "/chat/completions", "data: {\"choices\":[]}\n\ndata: [DONE]\n\n", "authorization: bearer fixture-key", ""),
    ];
    for (wire, path, stream, credential_header, event) in cases {
        let (base, seen) = serve(reply("200 OK", "text/event-stream; charset=utf-8", stream));
        let (result, outcome) = run_evidence(
            &preset(&format!("{base}/"), wire, path),
            "fixture-key",
            TIMEOUT,
        );
        assert_eq!(outcome, Ok(()));
        assert!(result.completed, "{wire:?}");
        assert_eq!(
            (
                result.status_code,
                result.media_type.as_str(),
                result.model.as_str()
            ),
            (200, "text/event-stream", "fixture-model")
        );
        assert_eq!(
            result.events.iter().any(|name| name == event),
            !event.is_empty(),
            "{:?}",
            result.events
        );
        let seen = seen.recv_timeout(TIMEOUT).unwrap();
        let head = seen.head.to_ascii_lowercase();
        assert!(
            head.starts_with(&format!("post /v1{path} http/1.1")),
            "{head}"
        );
        assert!(head.contains(credential_header), "{head}");
        assert!(head.contains("content-type: application/json"), "{head}");
        assert_eq!(
            head.contains("anthropic-version: 2023-06-01"),
            wire == Wire::AnthropicMessages
        );
        assert_eq!(
            head.contains("authorization:"),
            wire != Wire::AnthropicMessages
        );
        let body: serde_json::Value = serde_json::from_str(&seen.body).unwrap();
        assert_eq!(
            (body["model"].as_str(), body["stream"].as_bool()),
            (Some("fixture-model"), Some(true))
        );
    }
}

#[test]
fn an_empty_credential_or_invalid_preset_fails_before_any_request() {
    let (base, seen) = serve(reply("200 OK", "text/event-stream", ""));
    let (result, outcome) = run_evidence(
        &preset(&base, Wire::OpenAiResponses, "/responses"),
        "",
        TIMEOUT,
    );
    assert_eq!(
        outcome.unwrap_err(),
        "provider: an explicit credential is required"
    );
    assert_eq!(result.status_code, 0);
    let (result, outcome) = run_evidence(
        &preset("://invalid", Wire::OpenAiResponses, "/responses"),
        "fixture-key",
        TIMEOUT,
    );
    assert_eq!(
        outcome.unwrap_err(),
        "provider: preset has an invalid base URL"
    );
    assert_eq!(result.status_code, 0);
    assert!(seen.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn a_provider_error_status_is_kept_in_the_failed_result() {
    let (base, _seen) = serve(reply(
        "429 Too Many Requests",
        "application/json",
        "{\"error\":\"slow down\"}",
    ));
    let (result, outcome) = run_evidence(
        &preset(&base, Wire::OpenAiResponses, "/responses"),
        "fixture-key",
        TIMEOUT,
    );
    assert_eq!(result.status_code, 429);
    assert_eq!(
        outcome.unwrap_err(),
        "provider: evidence endpoint returned HTTP 429"
    );
}

#[test]
fn a_reply_that_is_not_a_complete_well_formed_stream_fails() {
    let cases = [
        (
            reply("200 OK", "application/json", "{}"),
            "provider: expected text/event-stream, got \"application/json\"",
        ),
        (
            reply("200 OK", "text/event-stream", "data: not-json\n\n"),
            "provider: malformed SSE JSON",
        ),
        (
            reply(
                "200 OK",
                "text/event-stream",
                "data: {\"type\":\"response.created\"}\n\n",
            ),
            "provider: stream ended without a completion marker",
        ),
        (
            reply("200 OK", "text/event-stream", &"x".repeat((1 << 20) + 1)),
            "provider: evidence response exceeded 1 MiB",
        ),
    ];
    for (response, reason) in cases {
        let (base, _seen) = serve(response);
        let (result, outcome) = run_evidence(
            &preset(&base, Wire::OpenAiResponses, "/responses"),
            "fixture-key",
            TIMEOUT,
        );
        assert_eq!(outcome.unwrap_err(), reason);
        assert_eq!(result.status_code, 200);
    }
}

#[test]
fn a_redirect_is_reported_and_not_followed_with_the_credential() {
    let (destination, reached) = serve(reply("200 OK", "text/event-stream", ""));
    let (base, _seen) = serve(format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {destination}/responses\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"));
    let (result, outcome) = run_evidence(
        &preset(&base, Wire::OpenAiResponses, "/responses"),
        "fixture-key",
        TIMEOUT,
    );
    assert_eq!(result.status_code, 307);
    assert_eq!(
        outcome.unwrap_err(),
        "provider: evidence endpoint returned HTTP 307"
    );
    assert!(reached.recv_timeout(Duration::from_millis(300)).is_err());
}

#[test]
fn a_silent_endpoint_fails_at_the_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let (result, outcome) = run_evidence(
        &preset(&base, Wire::OpenAiResponses, "/responses"),
        "fixture-key",
        Duration::from_millis(200),
    );
    let reason = outcome.unwrap_err();
    assert!(
        reason.starts_with("provider: evidence request failed"),
        "{reason}"
    );
    assert_eq!(result.status_code, 0);
    drop(listener);
}
