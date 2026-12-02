use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use oxap_client::{AgentServiceClient, Session};
use oxap_protocol::{
    Admission, Envelope, EnvelopeType, Message, MessageContent, MessageRole, MessageSubmitRequest,
    RequestedDeliveryMode, RunId, SessionId, SessionOpenRequest, SessionOpenResponse,
};

struct Wire {
    delivered: AtomicUsize,
    early: AtomicBool,
    submitted: Mutex<Option<Sender<String>>>,
    settled: Mutex<Option<Receiver<String>>>,
}

fn read_request(stream: &TcpStream) -> (String, Vec<u8>) {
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
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (line, body)
}

fn reply(stream: &mut TcpStream, envelope: &Envelope) {
    let body = serde_json::to_string(envelope).unwrap();
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body.as_bytes()).unwrap();
}

fn settlement(kind: EnvelopeType, sequence: u64, payload: String) -> String {
    let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
    let mut envelope = Envelope::new(kind, format!("e-{sequence}"), &payload).unwrap();
    envelope.session_id = Some(SessionId::new("s-1"));
    envelope.run_id = Some(RunId::new("run-1"));
    envelope.sequence = Some(sequence);
    format!("data: {}\n\n", serde_json::to_string(&envelope).unwrap())
}

fn serve(wire: Arc<Wire>, mut stream: TcpStream, frames: Vec<String>) {
    let (line, body) = read_request(&stream);
    if line.starts_with("GET ") {
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        let waiting = wire.settled.lock().unwrap().take();
        let mut frames = frames;
        if let Some(settled) = waiting {
            let request = settled.recv_timeout(Duration::from_secs(10)).unwrap();
            frames = vec![settlement(
                EnvelopeType::RUN_STEER_APPLIED,
                2,
                format!(
                    r#"{{"session_id":"s-1","run_id":"run-1","submission_id":"sub-steer","request_id":"{request}","message_ids":["m-1"],"boundary":"turn"}}"#
                ),
            )];
        }
        stream.write_all(frames.concat().as_bytes()).unwrap();
        std::thread::sleep(Duration::from_secs(2));
        return;
    }
    let request = Envelope::parse(&body).unwrap();
    let mut answer = if line.contains("/submit") {
        let submitted = wire.submitted.lock().unwrap().take().unwrap();
        submitted.send(request.id.as_str().to_owned()).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        if wire.delivered.load(Ordering::SeqCst) != 0 {
            wire.early.store(true, Ordering::SeqCst);
        }
        let payload: serde_json::Value = serde_json::from_str(r#"{"target_sequence":1,"session_id":"s-1","accepted":true,"submission_id":"sub-steer","requested_delivery":"steer","effective_delivery":"steer","admission":"steered","run_id":"run-1","status":"running","message_ids":["m-1"]}"#).unwrap();
        let mut admitted =
            Envelope::new(EnvelopeType::SESSION_MESSAGE_SUBMIT_RESPONSE, "r", &payload).unwrap();
        admitted.run_id = Some(RunId::new("run-1"));
        admitted
    } else {
        let payload = SessionOpenResponse {
            session_id: SessionId::new("s-1"),
            ..SessionOpenResponse::default()
        };
        Envelope::new(EnvelopeType::SESSION_OPEN_RESPONSE, "o", &payload).unwrap()
    };
    answer.in_reply_to = Some(request.id);
    answer.session_id = Some(SessionId::new("s-1"));
    reply(&mut stream, &answer);
}

fn wired(frames: Vec<String>) -> (Session, Arc<Wire>) {
    let (submitted, settled) = channel();
    let wire = Arc::new(Wire {
        delivered: AtomicUsize::new(0),
        early: AtomicBool::new(false),
        submitted: Mutex::new(Some(submitted)),
        settled: Mutex::new(frames.is_empty().then_some(settled)),
    });
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let served = wire.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let wire = served.clone();
            let frames = frames.clone();
            std::thread::spawn(move || serve(wire, stream.unwrap(), frames));
        }
    });
    let session = AgentServiceClient::new(&addr.to_string())
        .unwrap()
        .open("memory", SessionOpenRequest::default())
        .unwrap();
    (session, wire)
}

#[test]
fn a_steer_settlement_arriving_before_its_admission_is_delivered_after_submit_returns() {
    let (session, wire) = wired(Vec::new());
    let mut stream = session.events().unwrap();
    let counted = wire.clone();
    let reader = std::thread::spawn(move || {
        let envelope = stream.next().unwrap().unwrap();
        counted.delivered.fetch_add(1, Ordering::SeqCst);
        envelope
    });
    let admitted = session
        .submit(MessageSubmitRequest {
            delivery: RequestedDeliveryMode::STEER,
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text("wait"),
                ..Message::default()
            }],
            ..MessageSubmitRequest::default()
        })
        .unwrap();
    assert_eq!(admitted.admission, Admission::STEERED);
    let envelope = reader.join().unwrap();
    assert!(
        !wire.early.load(Ordering::SeqCst),
        "the stream delivered a steer settlement before its submit was admitted"
    );
    assert_eq!(envelope.envelope_type, EnvelopeType::RUN_STEER_APPLIED);
    let payload: serde_json::Value = serde_json::from_str(envelope.payload.unwrap().get()).unwrap();
    assert_eq!(payload["submission_id"], "sub-steer");
}

#[test]
fn a_steer_settlement_for_a_request_this_session_is_not_submitting_is_delivered_in_order() {
    let dropped = settlement(
        EnvelopeType::RUN_STEER_DROPPED,
        1,
        r#"{"session_id":"s-1","run_id":"run-1","submission_id":"sub-other","request_id":"req-other","reason":{"code":"run_terminated","message":"the run ended"}}"#.into(),
    );
    let completed = settlement(
        EnvelopeType::RUN_COMPLETED,
        2,
        r#"{"session_id":"s-1","run_id":"run-1"}"#.into(),
    );
    let (session, _) = wired(vec![dropped, completed]);
    let seen: Vec<_> = session
        .events()
        .unwrap()
        .map(|item| item.unwrap().envelope_type)
        .collect();
    assert_eq!(
        seen,
        [EnvelopeType::RUN_STEER_DROPPED, EnvelopeType::RUN_COMPLETED]
    );
}
