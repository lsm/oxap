mod support;

use std::sync::Arc;
use std::time::Duration;

use futures::channel::mpsc::{unbounded, UnboundedSender};
use oxap_adapter::{
    Adapter, BoxFuture, CallResolution, CallResolver, Descriptor, EventStream,
    InteractionResolution, OpenRequest, Recovery, ResumeRequest, Session, SubmitRequest,
};
use oxap_protocol::{
    ActionCallResolveResponse, Envelope, EnvelopeType, MessageSubmitResponse, ResolveReason,
    RunCancelResponse, RunId, SessionState,
};
use oxap_serve::endpoint::{Endpoint, EndpointOptions};
use oxap_serve::{Hub, Registry};
use serde_json::{json, Value};

struct SlowAck(Box<dyn Session>);

impl Session for SlowAck {
    fn submit(
        &self,
        request: SubmitRequest,
    ) -> BoxFuture<'_, (MessageSubmitResponse, EventStream)> {
        self.0.submit(request)
    }
    fn state(&self) -> BoxFuture<'_, SessionState> {
        self.0.state()
    }
    fn resolve(&self, resolution: InteractionResolution) -> BoxFuture<'_, ()> {
        self.0.resolve(resolution)
    }
    fn cancel(&self, run_id: RunId) -> BoxFuture<'_, RunCancelResponse> {
        Box::pin(async move {
            let ack = self.0.cancel(run_id).await;
            std::thread::sleep(Duration::from_millis(200));
            ack
        })
    }
    fn resume(&self, request: ResumeRequest) -> BoxFuture<'_, (Recovery, EventStream)> {
        self.0.resume(request)
    }
    fn close(&self) -> BoxFuture<'_, ()> {
        self.0.close()
    }
}

struct Slow(Arc<dyn Adapter>);

impl Adapter for Slow {
    fn probe(&self) -> BoxFuture<'_, Descriptor> {
        self.0.probe()
    }
    fn open(&self, request: OpenRequest) -> BoxFuture<'_, Box<dyn Session>> {
        Box::pin(async move {
            let inner = self.0.open(request).await?;
            Ok(Box::new(SlowAck(inner)) as Box<dyn Session>)
        })
    }
}

struct Settling {
    inner: Box<dyn Session>,
    stream: std::sync::Mutex<Option<UnboundedSender<Result<Envelope, oxap_adapter::Error>>>>,
    settled: std::sync::Mutex<bool>,
}

impl Session for Settling {
    fn submit(
        &self,
        request: SubmitRequest,
    ) -> BoxFuture<'_, (MessageSubmitResponse, EventStream)> {
        Box::pin(async move {
            let (admission, _inner) = self.inner.submit(request).await?;
            let (events, stream) = unbounded();
            *self.stream.lock().unwrap() = Some(events);
            Ok((admission, Box::pin(stream) as EventStream))
        })
    }
    fn state(&self) -> BoxFuture<'_, SessionState> {
        self.inner.state()
    }
    fn resolve(&self, resolution: InteractionResolution) -> BoxFuture<'_, ()> {
        self.inner.resolve(resolution)
    }
    fn cancel(&self, run_id: RunId) -> BoxFuture<'_, RunCancelResponse> {
        self.inner.cancel(run_id)
    }
    fn resume(&self, request: ResumeRequest) -> BoxFuture<'_, (Recovery, EventStream)> {
        self.inner.resume(request)
    }
    fn close(&self) -> BoxFuture<'_, ()> {
        self.inner.close()
    }
    fn call_resolver(&self) -> Option<&dyn CallResolver> {
        Some(self)
    }
}

impl CallResolver for Settling {
    fn resolve_call(&self, resolution: CallResolution) -> BoxFuture<'_, ActionCallResolveResponse> {
        Box::pin(async move {
            let request = resolution.request;
            let mut answer = ActionCallResolveResponse {
                accepted: true,
                session_id: request.session_id.clone(),
                run_id: request.run_id.clone(),
                tool_call_id: request.tool_call_id.clone(),
                interaction_id: request.interaction_id.clone(),
                ..ActionCallResolveResponse::default()
            };
            let events = self.stream.lock().unwrap().clone().unwrap();
            let call = |kind: EnvelopeType, sequence: u64| {
                let payload = json!({"session_id": "s", "run_id": request.run_id,
                                     "tool_call_id": "t", "request_id": resolution.request_id});
                let mut event = Envelope::new(kind, format!("e{sequence}"), &payload).unwrap();
                event.session_id = Some(request.session_id.clone());
                event.run_id = Some(request.run_id.clone());
                event.sequence = Some(sequence);
                event
            };
            if request.started.is_none() {
                *self.settled.lock().unwrap() = true;
                let completed = call(EnvelopeType::ACTION_CALL_COMPLETED, 1);
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(100));
                    let _ = events.unbounded_send(Ok(completed));
                });
            } else if *self.settled.lock().unwrap() {
                answer.accepted = false;
                answer.reason = ResolveReason::ALREADY_RESOLVED;
            } else {
                let started = call(EnvelopeType::ACTION_CALL_STARTED, 1);
                events.unbounded_send(Ok(started)).unwrap();
                std::thread::sleep(Duration::from_millis(200));
            }
            Ok(answer)
        })
    }
}

struct Settles(Arc<dyn Adapter>);

impl Adapter for Settles {
    fn probe(&self) -> BoxFuture<'_, Descriptor> {
        self.0.probe()
    }
    fn open(&self, request: OpenRequest) -> BoxFuture<'_, Box<dyn Session>> {
        Box::pin(async move {
            let inner = self.0.open(request).await?;
            let stream = std::sync::Mutex::default();
            let settled = std::sync::Mutex::default();
            let session = Settling {
                inner,
                stream,
                settled,
            };
            Ok(Box::new(session) as Box<dyn Session>)
        })
    }
}

fn run(hub: &Hub, lines: &[Value]) -> Vec<Value> {
    let endpoint = Endpoint::new(
        hub,
        EndpointOptions {
            adapter: "memory".into(),
            shutdown: Some(Duration::from_millis(200)),
            ..EndpointOptions::default()
        },
    )
    .unwrap();
    let input: Vec<String> = lines.iter().map(Value::to_string).collect();
    let out = support::Captured::default();
    endpoint
        .run(std::io::Cursor::new(input.join("\n")), out.clone())
        .unwrap();
    out.values()
}

fn request(kind: &str, id: &str, payload: Value) -> Value {
    json!({
        "protocol": "oxap",
        "version": "0.2",
        "profile": "oxap.agent-control-core",
        "type": kind,
        "id": id,
        "session_id": "s",
        "payload": payload,
    })
}

fn open() -> Value {
    request("session.open.request", "o", json!({"session_id": "s"}))
}

fn answer<'a>(answered: &'a [Value], id: &str) -> &'a Value {
    answered
        .iter()
        .find(|line| line["in_reply_to"] == id)
        .unwrap_or_else(|| panic!("nothing answered {id}: {answered:?}"))
}

fn wait_for(out: &support::Captured, found: impl Fn(&Value) -> bool) -> Value {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(line) = out.values().into_iter().find(|line| found(line)) {
            return line;
        }
        assert!(std::time::Instant::now() < deadline, "{:?}", out.values());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_cancel_answers_its_intent_before_the_run_stream_carries_the_cancellation() {
    use std::io::Write;
    let mut registry = Registry::new();
    registry
        .register(
            "slow",
            Arc::new(Slow(Registry::default_registry().lookup("memory").unwrap())),
        )
        .unwrap();
    let hub = Hub::new(registry);
    let endpoint = Endpoint::new(
        &hub,
        EndpointOptions {
            adapter: "slow".into(),
            ..EndpointOptions::default()
        },
    )
    .unwrap();
    let (reader, mut writer) = std::io::pipe().unwrap();
    let out = support::Captured::default();
    let served_out = out.clone();
    let served =
        std::thread::spawn(move || endpoint.run(std::io::BufReader::new(reader), served_out));
    let mut send = |line: Value| writeln!(writer, "{line}").unwrap();
    send(open());
    send(request(
        "session.message.submit.request",
        "m",
        json!({"session_id": "s", "delivery": "auto", "messages": [{"role": "user", "content": "run"}]}),
    ));
    let run_id = wait_for(&out, |line| line["in_reply_to"] == "m")["run_id"]
        .as_str()
        .unwrap()
        .to_owned();
    send(request(
        "run.cancel.request",
        "x",
        json!({"session_id": "t", "run_id": run_id}),
    ));
    send(request(
        "run.cancel.request",
        "c",
        json!({"session_id": "s", "run_id": run_id}),
    ));
    let cancelled = wait_for(&out, |line| line["type"] == "run.cancelled");
    assert_eq!(cancelled["run_id"], run_id.as_str());
    drop(writer);
    served.join().unwrap().unwrap();
    let answered = out.values();
    let acknowledged = answer(&answered, "c");
    assert_eq!(
        acknowledged["type"], "run.cancel.response",
        "{acknowledged}"
    );
    assert_eq!(acknowledged["run_id"], run_id.as_str());
    assert_eq!(acknowledged["session_id"], "s");
    let at = |found: &dyn Fn(&Value) -> bool| answered.iter().position(found);
    assert!(
        at(&|line| line["in_reply_to"] == "c") < at(&|line| line["type"] == "run.cancelled"),
        "{answered:?}"
    );
    assert_eq!(
        answer(&answered, "x")["payload"]["error"]["code"],
        "scope_mismatch"
    );
}

fn resolving(arms: &[(&str, Value)], until: &str) -> Vec<Value> {
    use std::io::Write;
    let mut registry = Registry::new();
    let memory = Registry::default_registry().lookup("memory").unwrap();
    registry
        .register("settles", Arc::new(Settles(memory)))
        .unwrap();
    let hub = Hub::new(registry);
    let options = EndpointOptions {
        adapter: "settles".into(),
        shutdown: Some(Duration::from_millis(200)),
        ..EndpointOptions::default()
    };
    let endpoint = Endpoint::new(&hub, options).unwrap();
    let (reader, mut writer) = std::io::pipe().unwrap();
    let out = support::Captured::default();
    let served_out = out.clone();
    let served =
        std::thread::spawn(move || endpoint.run(std::io::BufReader::new(reader), served_out));
    let mut send = |line: Value| writeln!(writer, "{line}").unwrap();
    send(open());
    send(request(
        "session.message.submit.request",
        "m",
        json!({"session_id": "s", "delivery": "auto", "messages": [{"role": "user", "content": "run"}]}),
    ));
    let run_id = wait_for(&out, |line| line["in_reply_to"] == "m")["run_id"].clone();
    for (id, arm) in arms {
        let mut asked = json!({"session_id": "s", "run_id": run_id, "interaction_id": "i",
                               "tool_call_id": "t", "requested_by": "oxap.agent",
                               "responded_by": "client"});
        asked
            .as_object_mut()
            .unwrap()
            .extend(arm.as_object().unwrap().clone());
        send(request("action.call.resolve.request", id, asked));
    }
    wait_for(&out, |line| {
        line["type"] == until && line.get("in_reply_to").is_none()
    });
    wait_for(&out, |line| line["in_reply_to"] == arms.last().unwrap().0);
    drop(writer);
    served.join().unwrap().unwrap();
    out.values()
}

#[test]
fn a_call_resolution_answers_before_the_run_stream_carries_the_events_it_caused() {
    let answered = resolving(&[("r", json!({"started": {}}))], "action.call.started");
    let at = |found: &dyn Fn(&Value) -> bool| answered.iter().position(found);
    let answer = at(&|line| line["in_reply_to"] == "r");
    let started = at(&|line| line["type"] == "action.call.started");
    assert!(answer.is_some() && answer < started, "{answered:?}");
}

#[test]
fn the_terminal_a_settling_resolution_causes_precedes_the_answer_to_the_next_request() {
    let arms = [
        ("r", json!({"result": "done"})),
        ("a", json!({"started": {}})),
    ];
    let answered = resolving(&arms, "action.call.completed");
    let at = |found: &dyn Fn(&Value) -> bool| answered.iter().position(found);
    let settled = at(&|line| line["in_reply_to"] == "r");
    let completed = at(&|line| line["type"] == "action.call.completed");
    let late = at(&|line| line["in_reply_to"] == "a");
    assert!(settled < completed && completed < late, "{answered:?}");
}

#[test]
fn a_resolution_naming_a_run_the_session_never_ran_is_refused_run_not_found() {
    let hub = Hub::new(Registry::default_registry());
    let answered = run(
        &hub,
        &[
            open(),
            request(
                "action.permission.resolve.request",
                "p",
                json!({"session_id": "s", "run_id": "r", "interaction_id": "i", "responded_by": "oxap-hub", "decision": "allow"}),
            ),
            request(
                "user.input.resolve.request",
                "u",
                json!({"session_id": "s", "run_id": "r", "interaction_id": "i", "responded_by": "oxap-hub"}),
            ),
        ],
    );
    for id in ["p", "u"] {
        let refused = &answer(&answered, id)["payload"]["error"];
        assert_eq!(refused["code"], "run_not_found", "{id}: {refused}");
    }
}

#[test]
fn a_settings_update_answers_and_then_publishes_the_state_in_its_own_sequence() {
    let hub = Hub::new(Registry::default_registry());
    let settings = |id: &str| {
        request(
            "session.settings.update.request",
            id,
            json!({"session_id": "s", "compaction_policy": {"kind": "tokens", "tokens": 1}}),
        )
    };
    let answered = run(&hub, &[open(), settings("a"), settings("b")]);
    let types: Vec<&str> = answered[1..]
        .iter()
        .map(|line| line["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "session.settings.update.response",
            "session.state.updated",
            "session.settings.update.response",
            "session.state.updated",
        ],
        "{answered:?}"
    );
    assert_eq!(answered[1]["in_reply_to"], "a");
    assert_eq!(answered[2]["sequence"], 1);
    assert_eq!(answered[4]["sequence"], 2);
    assert_eq!(answered[2]["session_id"], "s");
}
