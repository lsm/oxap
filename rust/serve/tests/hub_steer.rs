mod support;

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use futures::channel::mpsc::{unbounded, UnboundedSender};
use futures::executor::block_on;
use futures::{FutureExt, StreamExt};
use oxap_adapter::{
    Adapter, BoxFuture, Descriptor, Error, EventStream, InteractionResolution, OpenRequest,
    Recovery, ResumeRequest, Session, SubmitRequest,
};
use oxap_protocol::{
    Admission, EffectiveDeliveryMode, Envelope, EnvelopeType, Message, MessageContent, MessageRole,
    MessageSubmitRequest, MessageSubmitResponse, ProtocolError, RequestedDeliveryMode,
    RunCancelResponse, RunId, RunStatus, RunSteerAppliedPayload, RunSteerDroppedPayload,
    SessionState, SessionStatus, SteerBoundary,
};
use oxap_serve::stdio::StdioOptions;
use oxap_serve::{Hub, HubError, HubSession, Registry, Subscription};

type Sender = UnboundedSender<Result<Envelope, Error>>;

#[derive(Clone, Default)]
struct Stub {
    stream: Arc<Mutex<Option<Sender>>>,
    emits: Vec<Envelope>,
    refusal: Option<(RunId, &'static str, Option<u64>)>,
    steer_run: RunId,
    boundary: Option<u64>,
}

impl Adapter for Stub {
    fn probe(&self) -> BoxFuture<'_, Descriptor> {
        Box::pin(async { Ok(Descriptor::default()) })
    }

    fn open(&self, _: OpenRequest) -> BoxFuture<'_, Box<dyn Session>> {
        let session: Box<dyn Session> = Box::new(self.clone());
        Box::pin(async move { Ok(session) })
    }
}

impl Session for Stub {
    fn submit(&self, submit: SubmitRequest) -> BoxFuture<'_, (MessageSubmitResponse, EventStream)> {
        if submit.request.delivery != RequestedDeliveryMode::STEER {
            let (sender, receiver) = unbounded();
            *self.stream.lock().unwrap() = Some(sender);
            let admission = MessageSubmitResponse {
                session_id: "s".into(),
                accepted: true,
                admission: Admission::STARTED,
                run_id: Some("run-1".into()),
                status: RunStatus::RUNNING,
                ..MessageSubmitResponse::default()
            };
            let stream: EventStream = Box::pin(receiver);
            return Box::pin(async move { Ok((admission, stream)) });
        }
        let sender = self.stream.lock().unwrap().clone().unwrap();
        for envelope in &self.emits {
            sender.unbounded_send(Ok(envelope.clone())).unwrap();
        }
        let answer = match self.refusal.clone() {
            Some((run_id, reason, target_sequence)) => Err(Error::InvalidSteerTarget {
                run_id,
                reason,
                target_sequence,
            }),
            None => Ok(MessageSubmitResponse {
                session_id: "s".into(),
                accepted: true,
                submission_id: "sub-steer".into(),
                requested_delivery: RequestedDeliveryMode::STEER,
                effective_delivery: EffectiveDeliveryMode::STEER,
                admission: Admission::STEERED,
                run_id: Some(self.steer_run.clone()),
                status: RunStatus::RUNNING,
                target_sequence: self.boundary,
                ..MessageSubmitResponse::default()
            }),
        };
        let (_, closed) = unbounded();
        let stream: EventStream = Box::pin(closed);
        Box::pin(async move { answer.map(|admission| (admission, stream)) })
    }

    fn state(&self) -> BoxFuture<'_, SessionState> {
        let state = SessionState {
            session_id: "s".into(),
            status: SessionStatus::RUNNING,
            ..SessionState::default()
        };
        Box::pin(async move { Ok(state) })
    }

    fn resolve(&self, _: InteractionResolution) -> BoxFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    fn cancel(&self, _: RunId) -> BoxFuture<'_, RunCancelResponse> {
        Box::pin(async { Err(Error::RunNotFound) })
    }

    fn resume(&self, _: ResumeRequest) -> BoxFuture<'_, (Recovery, EventStream)> {
        let (_, receiver) = unbounded();
        let stream: EventStream = Box::pin(receiver);
        Box::pin(async move { Ok((Recovery::default(), stream)) })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}

fn event(
    kind: EnvelopeType,
    run: &str,
    sequence: u64,
    payload: &impl serde::Serialize,
) -> Envelope {
    let mut envelope = Envelope::new(kind, format!("event-{sequence}"), payload).unwrap();
    envelope.session_id = Some("s".into());
    envelope.run_id = Some(run.into());
    envelope.sequence = Some(sequence);
    envelope
}

fn delta(run: &str, sequence: u64) -> Envelope {
    event(
        EnvelopeType::CONTENT_DELTA,
        run,
        sequence,
        &serde_json::json!({"session_id": "s", "run_id": run}),
    )
}

fn applied(sequence: u64, request: &str) -> Envelope {
    let payload = RunSteerAppliedPayload {
        session_id: "s".into(),
        run_id: "run-1".into(),
        submission_id: "sub-steer".into(),
        request_id: request.into(),
        message_ids: Vec::new(),
        boundary: SteerBoundary::TURN,
    };
    event(EnvelopeType::RUN_STEER_APPLIED, "run-1", sequence, &payload)
}

fn dropped(sequence: u64) -> Envelope {
    let payload = RunSteerDroppedPayload {
        session_id: "s".into(),
        run_id: "run-1".into(),
        submission_id: "sub-steer".into(),
        request_id: "req-steer".into(),
        reason: ProtocolError {
            code: "run_terminated".into(),
            message: "the run ended".into(),
            ..ProtocolError::default()
        },
    };
    event(EnvelopeType::RUN_STEER_DROPPED, "run-1", sequence, &payload)
}

struct Steering {
    hub: Hub,
    stub: Stub,
    session: Arc<HubSession>,
    events: Subscription,
}

fn steering(stub: Stub) -> Steering {
    let mut registry = Registry::new();
    registry.register("stub", Arc::new(stub.clone())).unwrap();
    let hub = Hub::new(registry);
    let opening = OpenRequest {
        session_id: "s".into(),
        ..OpenRequest::default()
    };
    let session = block_on(hub.open("stub", opening)).unwrap().session;
    let started = block_on(session.submit(SubmitRequest {
        request: MessageSubmitRequest {
            session_id: "s".into(),
            ..MessageSubmitRequest::default()
        },
        ..SubmitRequest::default()
    }))
    .unwrap();
    assert_eq!(started.run_id, Some("run-1".into()));
    let events = hub.subscribe(&"s".into()).unwrap();
    Steering {
        hub,
        stub,
        session,
        events,
    }
}

fn steer(target: Option<&str>) -> SubmitRequest {
    SubmitRequest {
        request: MessageSubmitRequest {
            session_id: "s".into(),
            delivery: RequestedDeliveryMode::STEER,
            target_run_id: target.map(RunId::from),
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text("change course"),
                ..Message::default()
            }],
            ..MessageSubmitRequest::default()
        },
        envelope_id: "req-steer".into(),
    }
}

fn next(events: &mut Subscription) -> Envelope {
    block_on(events.next()).unwrap().unwrap()
}

fn nothing_yet(events: &mut Subscription, what: &str) {
    thread::sleep(Duration::from_millis(50));
    if let Some(Some(Ok(envelope))) = events.next().now_or_never() {
        panic!(
            "{what} published {} before the response was observable",
            envelope.envelope_type
        );
    }
}

fn submitted(steering: &Steering, target: Option<&str>) -> Result<MessageSubmitResponse, HubError> {
    block_on(steering.session.submit_until_published(steer(target)))
}

#[test]
fn a_steer_settlement_waits_for_the_response_that_admits_it() {
    let mut steering = steering(Stub {
        emits: vec![applied(2, "req-steer")],
        steer_run: "run-1".into(),
        ..Stub::default()
    });
    let admission = submitted(&steering, Some("run-1")).unwrap();
    assert_eq!(admission.admission, Admission::STEERED);
    nothing_yet(
        &mut steering.events,
        "a settlement the adapter emitted inside submit",
    );

    steering.session.published(&"some-other-request".into());
    nothing_yet(&mut steering.events, "an unrelated submit's publication");

    steering.session.published(&"req-steer".into());
    let settled = next(&mut steering.events);
    assert_eq!(settled.envelope_type, EnvelopeType::RUN_STEER_APPLIED);
    let payload: RunSteerAppliedPayload = settled.decode_payload().unwrap();
    assert_eq!(payload.request_id, "req-steer".into());
    nothing_yet(&mut steering.events, "a repeated publication");
}

#[test]
fn a_refused_steer_publishes_up_to_its_boundary_and_holds_the_rest() {
    let mut steering = steering(Stub {
        emits: vec![delta("run-1", 1), dropped(2)],
        refusal: Some(("run-1".into(), "terminal", Some(1))),
        ..Stub::default()
    });
    assert!(submitted(&steering, Some("run-1")).is_err());
    let first = next(&mut steering.events);
    assert_eq!(first.envelope_type, EnvelopeType::CONTENT_DELTA);
    nothing_yet(&mut steering.events, "a refusal's withheld settlement");

    steering.session.published(&"req-steer".into());
    let rest = next(&mut steering.events);
    assert_eq!(rest.envelope_type, EnvelopeType::RUN_STEER_DROPPED);
}

#[test]
fn a_refused_steer_without_a_boundary_holds_everything_since_it_was_armed() {
    let mut steering = steering(Stub {
        emits: vec![delta("run-1", 1), dropped(2)],
        refusal: Some(("run-9".into(), "unknown_target", None)),
        ..Stub::default()
    });
    assert!(submitted(&steering, Some("run-1")).is_err());
    nothing_yet(&mut steering.events, "a refusal without a boundary");

    steering.session.published(&"req-steer".into());
    let first = next(&mut steering.events);
    assert_eq!(first.envelope_type, EnvelopeType::CONTENT_DELTA);
    let rest = next(&mut steering.events);
    assert_eq!(rest.envelope_type, EnvelopeType::RUN_STEER_DROPPED);
}

#[test]
fn a_steer_admission_holds_the_run_it_admitted_as_well_as_the_one_it_named() {
    let mut steering = steering(Stub {
        steer_run: "run-2".into(),
        ..Stub::default()
    });
    let admission = submitted(&steering, None).unwrap();
    assert_eq!(admission.run_id, Some("run-2".into()));
    let sender = steering.stub.stream.lock().unwrap().clone().unwrap();
    sender.unbounded_send(Ok(delta("run-2", 1))).unwrap();
    sender.unbounded_send(Ok(delta("run-1", 1))).unwrap();
    nothing_yet(&mut steering.events, "the admitted run");

    steering.session.published(&"req-steer".into());
    assert_eq!(next(&mut steering.events).run_id, Some("run-2".into()));
    assert_eq!(next(&mut steering.events).run_id, Some("run-1".into()));
}

#[test]
fn closing_the_session_publishes_what_a_steer_held() {
    let mut steering = steering(Stub {
        emits: vec![applied(2, "req-steer")],
        steer_run: "run-1".into(),
        ..Stub::default()
    });
    submitted(&steering, Some("run-1")).unwrap();
    nothing_yet(&mut steering.events, "a settlement before the close");
    block_on(steering.session.close()).unwrap();
    let settled = next(&mut steering.events);
    assert_eq!(settled.envelope_type, EnvelopeType::RUN_STEER_APPLIED);
}

#[test]
fn a_plain_submit_publishes_a_steer_settlement_once_it_returns() {
    let mut steering = steering(Stub {
        emits: vec![applied(2, "req-steer")],
        steer_run: "run-1".into(),
        ..Stub::default()
    });
    block_on(steering.session.submit(steer(Some("run-1")))).unwrap();
    let settled = next(&mut steering.events);
    assert_eq!(settled.envelope_type, EnvelopeType::RUN_STEER_APPLIED);
}

#[test]
fn a_steer_response_reaches_stdout_before_the_settlement_it_admits() {
    let steering = steering(Stub {
        emits: vec![applied(2, "req-steer")],
        steer_run: "run-1".into(),
        ..Stub::default()
    });
    let mut request = Envelope::new(
        EnvelopeType::SESSION_MESSAGE_SUBMIT_REQUEST,
        "req-steer",
        &steer(Some("run-1")).request,
    )
    .unwrap();
    request.session_id = Some("s".into());
    let lines = [
        r#"{"id":1,"op":"events","session_id":"s"}"#.to_owned(),
        format!(
            r#"{{"id":2,"op":"submit","session_id":"s","request":{}}}"#,
            serde_json::to_string(&request).unwrap()
        ),
        r#"{"id":3,"op":"sessions"}"#.to_owned(),
    ];
    let written = support::in_turn(&steering.hub, &lines, &StdioOptions::default());
    let response = written.iter().position(|line| line["id"] == 2);
    let settlement = written
        .iter()
        .position(|line| line["envelope"]["type"] == "run.steer.applied");
    assert!(response.is_some() && settlement.is_some(), "{written:?}");
    assert!(response < settlement, "{written:?}");
}
