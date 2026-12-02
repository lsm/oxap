use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use oxap_client::{final_text, AgentServiceClient, Error, Session};
use oxap_protocol::{
    Admission, Envelope, EnvelopeId, EnvelopeType, InputAnswer, InteractionId, Message,
    MessageContent, MessageRole, MessageSubmitRequest, MessageSubmitResponse, ModelsResponse,
    ParticipantId, PermissionResolveRequest, PermissionResolveResponse, RequestedDeliveryMode,
    RunCancelResponse, RunId, SessionId, SessionOpenRequest, SessionOpenResponse, SessionState,
    ToolsListResponse, UserInputResolveRequest, UserInputResolveResponse,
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
    reply: impl Fn(&str, Option<&Envelope>) -> (u16, Option<Envelope>) + Send + 'static,
) -> (Session, Seen) {
    stub_as(None, reply)
}

fn stub_as(
    participant: Option<&str>,
    reply: impl Fn(&str, Option<&Envelope>) -> (u16, Option<Envelope>) + Send + 'static,
) -> (Session, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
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
            let (status, envelope) = if target.starts_with("POST /adapters/") {
                let request = request.as_ref().unwrap();
                let state = SessionOpenResponse {
                    session_id: SessionId::new("s-1"),
                    ..SessionOpenResponse::default()
                };
                let mut envelope =
                    Envelope::new(EnvelopeType::SESSION_OPEN_RESPONSE, "o", &state).unwrap();
                envelope.in_reply_to = Some(request.id.clone());
                envelope.session_id = Some(SessionId::new("s-1"));
                (200, Some(envelope))
            } else {
                reply(&target, request.as_ref())
            };
            record.lock().unwrap().push((target, request));
            let body = envelope.map_or(String::new(), |envelope| {
                serde_json::to_string(&envelope).unwrap()
            });
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body.as_bytes()).unwrap();
        }
    });
    let mut client = AgentServiceClient::new(&addr.to_string()).unwrap();
    if let Some(participant) = participant {
        client = client.with_participant(ParticipantId::new(participant));
    }
    let session = client
        .open(
            "memory",
            SessionOpenRequest {
                session_id: Some(SessionId::new("s-1")),
                ..SessionOpenRequest::default()
            },
        )
        .unwrap();
    (session, seen)
}

fn reply(
    request: &Envelope,
    envelope_type: EnvelopeType,
    payload: &impl serde::Serialize,
) -> Envelope {
    let mut envelope = Envelope::new(envelope_type, "r", payload).unwrap();
    envelope.in_reply_to = Some(request.id.clone());
    envelope.session_id = request.session_id.clone();
    envelope.run_id = request.run_id.clone();
    envelope
}

fn hello() -> MessageSubmitRequest {
    MessageSubmitRequest {
        messages: vec![Message {
            role: MessageRole::USER,
            content: MessageContent::from_text("hello"),
            ..Message::default()
        }],
        delivery: RequestedDeliveryMode::AUTO,
        ..MessageSubmitRequest::default()
    }
}

fn refusal(error: Error, text: &str) {
    assert!(matches!(error, Error::Protocol(_)), "{error:?}");
    assert!(error.to_string().contains(text), "{error}");
}

#[test]
fn a_session_submits_reads_state_cancels_and_closes_on_a_live_hub() {
    let client = hub();
    let session = client
        .open(
            "memory",
            SessionOpenRequest {
                session_id: Some(SessionId::new("s-live")),
                ..SessionOpenRequest::default()
            },
        )
        .unwrap();

    let admission = session.submit(hello()).unwrap();
    assert!(admission.accepted, "{admission:?}");
    assert_eq!(admission.session_id.as_str(), "s-live");
    assert_eq!(admission.admission, Admission::STARTED);
    let run = admission.run_id.clone().unwrap();
    assert!(!run.as_str().is_empty());

    let state = session.state().unwrap();
    assert_eq!(state.session_id.as_str(), "s-live");

    let unknown = session.cancel(RunId::new("r-missing")).unwrap_err();
    assert!(matches!(unknown, Error::Server(_)), "{unknown:?}");
    let ack = session.cancel(run.clone()).unwrap();
    assert!(ack.accepted, "{ack:?}");
    assert_eq!(ack.run_id, run);

    let session = client
        .open(
            "memory",
            SessionOpenRequest {
                session_id: Some(SessionId::new("s-idle")),
                ..SessionOpenRequest::default()
            },
        )
        .unwrap();
    session.close().unwrap();
    let closed = session.state().unwrap_err();
    assert!(matches!(closed, Error::Server(_)), "{closed:?}");
    let again = session.close().unwrap_err();
    assert!(matches!(again, Error::Server(_)), "{again:?}");
}

#[test]
fn each_call_sends_its_envelope_to_the_session_route() {
    let (session, seen) = stub(|target, request| match target {
        "POST /sessions/s-1/submit" => {
            let request = request.unwrap();
            let payload = MessageSubmitResponse {
                session_id: SessionId::new("s-1"),
                accepted: true,
                ..MessageSubmitResponse::default()
            };
            (
                200,
                Some(reply(
                    request,
                    EnvelopeType::SESSION_MESSAGE_SUBMIT_RESPONSE,
                    &payload,
                )),
            )
        }
        "POST /sessions/s-1/cancel" => {
            let request = request.unwrap();
            let payload = RunCancelResponse {
                session_id: SessionId::new("s-1"),
                run_id: RunId::new("r-1"),
                accepted: true,
                ..RunCancelResponse::default()
            };
            (
                200,
                Some(reply(request, EnvelopeType::RUN_CANCEL_RESPONSE, &payload)),
            )
        }
        "GET /sessions/s-1/state" => {
            let payload = SessionState {
                session_id: SessionId::new("s-1"),
                ..SessionState::default()
            };
            let mut envelope =
                Envelope::new(EnvelopeType::SESSION_STATE_RESPONSE, "st", &payload).unwrap();
            envelope.session_id = Some(SessionId::new("s-1"));
            (200, Some(envelope))
        }
        "POST /sessions/s-1/close" => (204, None),
        other => panic!("unexpected {other}"),
    });

    assert!(session.submit(hello()).unwrap().accepted);
    assert!(session.cancel(RunId::new("r-1")).unwrap().accepted);
    assert_eq!(session.state().unwrap().session_id.as_str(), "s-1");
    session.close().unwrap();

    let seen = seen.lock().unwrap();
    let targets: Vec<_> = seen[1..]
        .iter()
        .map(|(target, _)| target.as_str())
        .collect();
    assert_eq!(
        targets,
        [
            "POST /sessions/s-1/submit",
            "POST /sessions/s-1/cancel",
            "GET /sessions/s-1/state",
            "POST /sessions/s-1/close"
        ]
    );
    let submit = seen[1].1.as_ref().unwrap();
    assert_eq!(
        submit.envelope_type,
        EnvelopeType::SESSION_MESSAGE_SUBMIT_REQUEST
    );
    assert_eq!(submit.session_id, Some(SessionId::new("s-1")));
    let submitted: MessageSubmitRequest = submit.decode_payload().unwrap();
    assert_eq!(submitted.session_id.as_str(), "s-1");
    let cancel = seen[2].1.as_ref().unwrap();
    assert_eq!(cancel.envelope_type, EnvelopeType::RUN_CANCEL_REQUEST);
    assert_eq!(cancel.run_id, Some(RunId::new("r-1")));
    assert!(seen[3].1.is_none());
    assert!(seen[4].1.is_none());
}

#[test]
fn a_request_naming_another_session_is_refused_before_it_is_sent() {
    let (session, seen) = stub(|target, _| panic!("unexpected {target}"));
    let request = MessageSubmitRequest {
        session_id: SessionId::new("s-other"),
        ..hello()
    };
    let error = session.submit(request).unwrap_err();
    refusal(
        error,
        "request session_id \"s-other\" does not match session \"s-1\"",
    );
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn a_reply_whose_payload_disagrees_with_its_envelope_is_refused() {
    let (session, _) = stub(|target, request| {
        let request = request.unwrap();
        match target {
            "POST /sessions/s-1/submit" => {
                let payload = MessageSubmitResponse {
                    session_id: SessionId::new("s-other"),
                    ..MessageSubmitResponse::default()
                };
                (
                    200,
                    Some(reply(
                        request,
                        EnvelopeType::SESSION_MESSAGE_SUBMIT_RESPONSE,
                        &payload,
                    )),
                )
            }
            _ => {
                let payload = RunCancelResponse {
                    session_id: SessionId::new("s-1"),
                    run_id: RunId::new("r-other"),
                    ..RunCancelResponse::default()
                };
                (
                    200,
                    Some(reply(request, EnvelopeType::RUN_CANCEL_RESPONSE, &payload)),
                )
            }
        }
    });
    refusal(
        session.submit(hello()).unwrap_err(),
        "/sessions/s-1/submit payload names session \"s-other\", envelope \"s-1\"",
    );
    refusal(
        session.cancel(RunId::new("r-1")).unwrap_err(),
        "/sessions/s-1/cancel payload names run \"r-other\", envelope \"r-1\"",
    );
}

#[test]
fn a_close_answered_with_anything_but_no_content_is_an_error() {
    let (session, _) = stub(|_, _| (200, None));
    match session.close().unwrap_err() {
        Error::Server(server) => {
            assert_eq!(server.status, 200);
            assert!(
                server.message.contains("want 204 No Content"),
                "{}",
                server.message
            );
        }
        other => panic!("{other:?}"),
    }
}

fn pending(session: &Session) -> InteractionId {
    let state = session.state().unwrap();
    state.active_runs[0].pending_interactions[0].clone()
}

#[test]
fn a_session_lists_tools_and_models_and_resolves_a_permission_and_an_input_on_a_live_hub() {
    let client = hub();
    let session = client
        .open(
            "memory",
            SessionOpenRequest {
                session_id: Some(SessionId::new("s-gates")),
                ..SessionOpenRequest::default()
            },
        )
        .unwrap();

    let tools = session.tools(&[]).unwrap();
    assert!(!tools.revision.is_empty());
    assert_eq!(tools.tools.session_id, Some(SessionId::new("s-gates")));
    assert!(!tools.tools.tools.is_empty());
    let models = session.models(&[]).unwrap();
    assert_eq!(models.revision, tools.revision);
    assert_eq!(models.models.session_id.as_str(), "s-gates");
    assert!(!models.models.models.is_empty());

    let run = session.submit(hello()).unwrap().run_id.unwrap();
    let permission = pending(&session);
    session
        .resolve_permission(PermissionResolveRequest {
            interaction_id: permission.clone(),
            requested_by: ParticipantId::new("reference.memory"),
            run_id: run.clone(),
            choice_id: "approve".into(),
            granted: true,
            ..PermissionResolveRequest::default()
        })
        .unwrap();
    let input = pending(&session);
    assert_ne!(input, permission);
    session
        .resolve_input(UserInputResolveRequest {
            interaction_id: input,
            requested_by: ParticipantId::new("reference.memory"),
            run_id: run,
            answers: vec![InputAnswer {
                question_id: "choice".into(),
                selected_option_ids: vec!["yes".into()],
                ..InputAnswer::default()
            }],
            ..UserInputResolveRequest::default()
        })
        .unwrap();
}

#[test]
fn catalogs_ask_for_degraded_features_and_resolutions_answer_as_the_client_participant() {
    let (session, seen) = stub_as(Some("control"), |target, request| {
        let (path, _) = target.split_once('?').unwrap_or((target, ""));
        match path {
            "GET /sessions/s-1/tools" => {
                let payload = ToolsListResponse {
                    session_id: Some(SessionId::new("s-1")),
                    ..ToolsListResponse::default()
                };
                let mut envelope =
                    Envelope::new(EnvelopeType::ACTION_TOOLS_LIST_RESPONSE, "t", &payload).unwrap();
                envelope.session_id = Some(SessionId::new("s-1"));
                envelope.capability_revision = Some("rev-1".into());
                (200, Some(envelope))
            }
            "GET /sessions/s-1/models" => {
                let payload = ModelsResponse {
                    session_id: SessionId::new("s-1"),
                    ..ModelsResponse::default()
                };
                let mut envelope =
                    Envelope::new(EnvelopeType::MODELS_RESPONSE, "m", &payload).unwrap();
                envelope.session_id = Some(SessionId::new("s-1"));
                envelope.capability_revision = Some("rev-1".into());
                (200, Some(envelope))
            }
            "POST /sessions/s-1/resolve" => {
                let request = request.unwrap();
                let payload = PermissionResolveResponse {
                    interaction_id: InteractionId::new("i-1"),
                    session_id: SessionId::new("s-1"),
                    run_id: RunId::new("r-1"),
                    accepted: true,
                };
                (
                    200,
                    Some(reply(
                        request,
                        EnvelopeType::ACTION_PERMISSION_RESOLVE_RESPONSE,
                        &payload,
                    )),
                )
            }
            other => panic!("unexpected {other}"),
        }
    });

    let tools = session.tools(&["tool calls", "a&b"]).unwrap();
    assert_eq!(tools.revision, "rev-1");
    let models = session.models(&["model_switch"]).unwrap();
    assert_eq!(models.revision, "rev-1");
    session
        .resolve_permission(PermissionResolveRequest {
            interaction_id: InteractionId::new("i-1"),
            requested_by: ParticipantId::new("agent"),
            run_id: RunId::new("r-1"),
            choice_id: "approve".into(),
            granted: true,
            ..PermissionResolveRequest::default()
        })
        .unwrap();

    let seen = seen.lock().unwrap();
    let targets: Vec<_> = seen[1..]
        .iter()
        .map(|(target, _)| target.as_str())
        .collect();
    assert_eq!(
        targets,
        [
            "GET /sessions/s-1/tools?allow_degraded=tool+calls&allow_degraded=a%26b",
            "GET /sessions/s-1/models?allow_degraded=model_switch",
            "POST /sessions/s-1/resolve"
        ]
    );
    let resolve = seen[3].1.as_ref().unwrap();
    assert_eq!(
        resolve.envelope_type,
        EnvelopeType::ACTION_PERMISSION_RESOLVE_REQUEST
    );
    assert_eq!(resolve.session_id, Some(SessionId::new("s-1")));
    assert_eq!(resolve.run_id, Some(RunId::new("r-1")));
    let resolved: PermissionResolveRequest = resolve.decode_payload().unwrap();
    assert_eq!(resolved.responded_by.as_str(), "control");
    assert_eq!(resolved.session_id.as_str(), "s-1");
}

#[test]
fn a_catalog_without_a_revision_and_a_resolution_of_another_interaction_are_refused() {
    let (session, _) = stub(|target, request| match target {
        "GET /sessions/s-1/tools" => {
            let payload = ToolsListResponse {
                session_id: Some(SessionId::new("s-1")),
                ..ToolsListResponse::default()
            };
            let mut envelope =
                Envelope::new(EnvelopeType::ACTION_TOOLS_LIST_RESPONSE, "t", &payload).unwrap();
            envelope.session_id = Some(SessionId::new("s-1"));
            (200, Some(envelope))
        }
        "GET /sessions/s-1/models" => {
            let payload = ModelsResponse {
                session_id: SessionId::new("s-other"),
                ..ModelsResponse::default()
            };
            let mut envelope = Envelope::new(EnvelopeType::MODELS_RESPONSE, "m", &payload).unwrap();
            envelope.session_id = Some(SessionId::new("s-1"));
            envelope.capability_revision = Some("rev-1".into());
            (200, Some(envelope))
        }
        "POST /sessions/s-1/resolve" => {
            let request = request.unwrap();
            let payload = UserInputResolveResponse {
                interaction_id: InteractionId::new("i-other"),
                session_id: SessionId::new("s-1"),
                run_id: RunId::new("r-1"),
                accepted: true,
            };
            (
                200,
                Some(reply(
                    request,
                    EnvelopeType::USER_INPUT_RESOLVE_RESPONSE,
                    &payload,
                )),
            )
        }
        other => panic!("unexpected {other}"),
    });
    refusal(
        session.tools(&[]).unwrap_err(),
        "/sessions/s-1/tools response carries no capability revision",
    );
    refusal(
        session.models(&[]).unwrap_err(),
        "/sessions/s-1/models payload names session \"s-other\", envelope \"s-1\"",
    );
    refusal(
        session
            .resolve_input(UserInputResolveRequest {
                interaction_id: InteractionId::new("i-1"),
                requested_by: ParticipantId::new("agent"),
                run_id: RunId::new("r-1"),
                ..UserInputResolveRequest::default()
            })
            .unwrap_err(),
        "/sessions/s-1/resolve response resolves interaction \"i-other\", want \"i-1\"",
    );
}

#[test]
fn a_submit_carries_the_envelope_id_its_caller_chose() {
    let (session, seen) = stub(|_, request| {
        let request = request.unwrap();
        let payload = MessageSubmitResponse {
            session_id: SessionId::new("s-1"),
            accepted: true,
            ..MessageSubmitResponse::default()
        };
        (
            200,
            Some(reply(
                request,
                EnvelopeType::SESSION_MESSAGE_SUBMIT_RESPONSE,
                &payload,
            )),
        )
    });
    let admission = session
        .submit_with_envelope_id(hello(), EnvelopeId::new("req-chosen"))
        .unwrap();
    assert!(admission.accepted);
    let seen = seen.lock().unwrap();
    let submit = seen[1].1.as_ref().unwrap();
    assert_eq!(submit.id.as_str(), "req-chosen");
    assert_eq!(submit.session_id, Some(SessionId::new("s-1")));
}

#[test]
fn final_text_reads_a_completed_run_from_a_live_hub_and_nothing_else() {
    let client = hub();
    let session = client
        .open(
            "memory",
            SessionOpenRequest {
                session_id: Some(SessionId::new("s-final")),
                ..SessionOpenRequest::default()
            },
        )
        .unwrap();
    let events = session.events().unwrap();
    let run = session.submit(hello()).unwrap().run_id.unwrap();
    session
        .resolve_permission(PermissionResolveRequest {
            interaction_id: pending(&session),
            requested_by: ParticipantId::new("reference.memory"),
            run_id: run.clone(),
            choice_id: "approve".into(),
            granted: true,
            ..PermissionResolveRequest::default()
        })
        .unwrap();
    session
        .resolve_input(UserInputResolveRequest {
            interaction_id: pending(&session),
            requested_by: ParticipantId::new("reference.memory"),
            run_id: run,
            answers: vec![InputAnswer {
                question_id: "choice".into(),
                selected_option_ids: vec!["yes".into()],
                ..InputAnswer::default()
            }],
            ..UserInputResolveRequest::default()
        })
        .unwrap();
    let texts: Vec<_> = events
        .map(|envelope| {
            let envelope = envelope.unwrap();
            (envelope.envelope_type.clone(), final_text(&envelope))
        })
        .filter(|(_, text)| text.is_some())
        .collect();
    assert_eq!(
        texts,
        [(
            EnvelopeType::RUN_COMPLETED,
            Some("The golden script completed.".to_owned())
        )]
    );
}
