use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::{Arc, Mutex};

use oxap_client::{AgentServiceClient, Error};
use oxap_protocol::{
    CapabilityDescriptor, Envelope, EnvelopeType, ErrorResponse, SessionId, SessionOpenRequest,
    SessionOpenResponse, ToolSourceAttachment,
};
use oxap_serve::http::{serve_http, HttpOptions};
use oxap_serve::{Hub, Registry};

type Seen = Arc<Mutex<Vec<(String, Option<Envelope>)>>>;

fn hub() -> AgentServiceClient {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let hub = Hub::new(Registry::default_registry());
    std::thread::spawn(move || serve_http(&hub, listener, &HttpOptions::default()));
    AgentServiceClient::new(&addr.to_string()).unwrap()
}

fn stub(
    reply: impl Fn(&str, Option<&Envelope>) -> (u16, Envelope) + Send + 'static,
) -> (AgentServiceClient, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let seen: Seen = Arc::default();
    let record = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let target = line.split(' ').take(2).collect::<Vec<_>>().join(" ");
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
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let request = (length > 0).then(|| Envelope::parse(&body).unwrap());
            let (status, envelope) = reply(&target, request.as_ref());
            record.lock().unwrap().push((target, request));
            let body = serde_json::to_string(&envelope).unwrap();
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body.as_bytes()).unwrap();
        }
    });
    (AgentServiceClient::new(&addr.to_string()).unwrap(), seen)
}

fn opened(request: &Envelope, session: &str) -> Envelope {
    let state = SessionOpenResponse {
        session_id: SessionId::new(session),
        ..SessionOpenResponse::default()
    };
    let mut envelope = Envelope::new(EnvelopeType::SESSION_OPEN_RESPONSE, "r", &state).unwrap();
    envelope.in_reply_to = Some(request.id.clone());
    envelope.session_id = Some(SessionId::new(session));
    envelope
}

fn failure(request: &Envelope, code: &str) -> Envelope {
    let mut payload = ErrorResponse::default();
    payload.error.code = code.into();
    payload.error.message = "no".into();
    let mut envelope = Envelope::new(EnvelopeType::ERROR_RESPONSE, "e", &payload).unwrap();
    envelope.in_reply_to = Some(request.id.clone());
    envelope.session_id = request.session_id.clone();
    envelope
}

fn named(session: &str) -> SessionOpenRequest {
    SessionOpenRequest {
        session_id: Some(SessionId::new(session)),
        ..SessionOpenRequest::default()
    }
}

fn refusal(error: Error, text: &str) {
    assert!(matches!(error, Error::Protocol(_)), "{error:?}");
    assert!(error.to_string().contains(text), "{error}");
}

#[test]
fn a_client_opens_a_named_and_an_unnamed_session_on_a_live_hub() {
    let client = hub();
    let session = client.open("memory", named("s-named")).unwrap();
    assert_eq!(session.id().as_str(), "s-named");
    assert_eq!(session.adapter(), "memory");

    let minted = client
        .open("memory", SessionOpenRequest::default())
        .unwrap();
    assert!(!minted.id().as_str().is_empty());
    assert_ne!(minted.id(), session.id());

    let refused = client.open("ghost", named("s-ghost")).unwrap_err();
    assert_eq!(refused.code(), Some("unknown_adapter"), "{refused}");
}

#[test]
fn each_request_carries_a_fresh_id_and_the_session_scope() {
    let (client, seen) = stub(|_, request| (200, opened(request.unwrap(), "s-1")));
    client.open("memory", named("s-1")).unwrap();
    client.open("memory", named("s-1")).unwrap();
    let seen = seen.lock().unwrap();
    let ids: Vec<_> = seen
        .iter()
        .map(|(target, request)| {
            assert_eq!(target, "POST /adapters/memory/sessions");
            let request = request.as_ref().unwrap();
            assert_eq!(request.envelope_type, EnvelopeType::SESSION_OPEN_REQUEST);
            assert_eq!(request.session_id, Some(SessionId::new("s-1")));
            assert_eq!(request.capability_revision, None);
            request.id.as_str().to_owned()
        })
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    assert!(ids.iter().all(|id| id.starts_with("client-")), "{ids:?}");
}

#[test]
fn attaching_tool_sources_cites_the_adapter_capability_revision() {
    let (client, seen) = stub(|target, request| match request {
        None => {
            assert_eq!(target, "GET /adapters/memory/capabilities");
            let mut envelope = Envelope::new(
                EnvelopeType::CAPABILITIES_RESPONSE,
                "c",
                &CapabilityDescriptor::default(),
            )
            .unwrap();
            envelope.capability_revision = Some("rev-7".into());
            (200, envelope)
        }
        Some(request) => (200, opened(request, "s-tools")),
    });
    let request = SessionOpenRequest {
        tool_sources: vec![ToolSourceAttachment::default()],
        ..named("s-tools")
    };
    client.open("memory", request).unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    let open = seen[1].1.as_ref().unwrap();
    assert_eq!(open.capability_revision.as_deref(), Some("rev-7"));
}

#[test]
fn a_response_citing_another_request_is_refused() {
    let (client, _) = stub(|_, request| {
        let mut envelope = opened(request.unwrap(), "s-1");
        envelope.in_reply_to = Some("someone-else".into());
        (200, envelope)
    });
    let error = client.open("memory", named("s-1")).unwrap_err();
    refusal(error, "response cites correlation \"someone-else\"");
}

#[test]
fn a_response_scoped_to_another_session_is_refused() {
    let (client, _) = stub(|_, request| (200, opened(request.unwrap(), "s-other")));
    let error = client.open("memory", named("s-1")).unwrap_err();
    refusal(
        error,
        "response is scoped to session \"s-other\", want \"s-1\"",
    );
}

#[test]
fn a_payload_naming_another_session_than_its_envelope_is_refused() {
    let (client, _) = stub(|_, request| {
        let mut envelope = opened(request.unwrap(), "s-payload");
        envelope.session_id = request.unwrap().session_id.clone();
        (200, envelope)
    });
    let error = client.open("memory", named("s-1")).unwrap_err();
    refusal(
        error,
        "payload names session \"s-payload\", envelope \"s-1\"",
    );
}

#[test]
fn an_error_response_is_correlated_and_scoped_before_it_is_reported() {
    let (client, _) = stub(|_, request| (409, failure(request.unwrap(), "session_exists")));
    let error = client.open("memory", named("s-1")).unwrap_err();
    assert_eq!(error.code(), Some("session_exists"), "{error}");

    let (client, _) = stub(|_, request| {
        let mut envelope = failure(request.unwrap(), "session_exists");
        envelope.in_reply_to = Some("someone-else".into());
        (409, envelope)
    });
    let error = client.open("memory", named("s-1")).unwrap_err();
    refusal(error, "error response cites correlation \"someone-else\"");

    let (client, _) = stub(|_, request| {
        let mut envelope = failure(request.unwrap(), "session_exists");
        envelope.session_id = Some(SessionId::new("s-other"));
        (409, envelope)
    });
    let error = client.open("memory", named("s-1")).unwrap_err();
    refusal(
        error,
        "error response is scoped to session \"s-other\", want \"s-1\"",
    );
}
