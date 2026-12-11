mod support;

use std::io::{BufReader, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::executor::block_on;
use oxap_adapter::memory::{Config, Memory};
use oxap_adapter::{
    Adapter, BoxFuture, Descriptor, EventStream, InteractionResolution, OpenRequest, Recovery,
    ResumeRequest, Session, SessionEvents, SubmitRequest,
};
use oxap_protocol::{
    Envelope, EnvelopeType, Message, MessageContent, MessageRole, MessageSubmitRequest,
    MessageSubmitResponse, RequestedDeliveryMode, RunCancelResponse, RunId, SessionState,
};
use oxap_serve::stdio::{serve, StdioOptions};
use oxap_serve::{Hub, Registry};
use serde_json::{json, Value};

type Sink = Arc<Mutex<Option<SessionEvents>>>;

struct Pushing(Box<dyn Session>, Sink);

impl Session for Pushing {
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
        self.0.cancel(run_id)
    }
    fn resume(&self, request: ResumeRequest) -> BoxFuture<'_, (Recovery, EventStream)> {
        self.0.resume(request)
    }
    fn close(&self) -> BoxFuture<'_, ()> {
        self.0.close()
    }
    fn publish_session_events(&self, events: SessionEvents) {
        *self.1.lock().unwrap() = Some(events);
    }
}

struct Pushers(Arc<dyn Adapter>, Sink);

impl Adapter for Pushers {
    fn probe(&self) -> BoxFuture<'_, Descriptor> {
        self.0.probe()
    }
    fn open(&self, request: OpenRequest) -> BoxFuture<'_, Box<dyn Session>> {
        Box::pin(async move {
            let inner = self.0.open(request).await?;
            Ok(Box::new(Pushing(inner, self.1.clone())) as Box<dyn Session>)
        })
    }
}

fn opened() -> (Hub, Sink) {
    let sink = Sink::default();
    let mut registry = Registry::new();
    let memory = Arc::new(Memory::new(Config::default()));
    registry
        .register("memory", Arc::new(Pushers(memory, sink.clone())))
        .unwrap();
    let hub = Hub::new(registry);
    let request = OpenRequest {
        session_id: "s".into(),
        ..OpenRequest::default()
    };
    block_on(hub.open("memory", request)).unwrap();
    (hub, sink)
}

fn oversized() -> Envelope {
    let payload = json!({"task": {"task_id": "t", "kind": "command", "status": "running",
                                  "cancellable": true, "label": "x".repeat(4096)}});
    Envelope {
        session_id: Some("s".into()),
        ..Envelope::new(EnvelopeType::SESSION_TASK_STARTED, "e", &payload).unwrap()
    }
}

fn wait_for(output: &support::Captured, wanted: impl Fn(&Value) -> bool) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let seen = output.values();
        if seen.iter().any(&wanted) {
            return seen;
        }
        assert!(Instant::now() < deadline, "{seen:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn ended_by_an_oversized_session_event(run_first: bool) -> Value {
    let (hub, sink) = opened();
    let (input, mut feed) = std::io::pipe().unwrap();
    let output = support::Captured::default();
    let (served_hub, served_output) = (hub.clone(), output.clone());
    let options = StdioOptions {
        frame_limit: 2048,
        ..StdioOptions::default()
    };
    let served = std::thread::spawn(move || {
        serve(&served_hub, BufReader::new(input), served_output, &options)
    });
    writeln!(feed, r#"{{"id":1,"op":"events","session_id":"s"}}"#).unwrap();
    wait_for(&output, |line| line["id"] == 1 && line.get("ok").is_some());
    if run_first {
        let entry = hub.session(&"s".into()).unwrap();
        block_on(entry.submit(SubmitRequest {
            request: MessageSubmitRequest {
                session_id: "s".into(),
                delivery: RequestedDeliveryMode::AUTO,
                messages: vec![Message {
                    role: MessageRole::USER,
                    content: MessageContent::from_text("go"),
                    ..Message::default()
                }],
                ..MessageSubmitRequest::default()
            },
            ..SubmitRequest::default()
        }))
        .unwrap();
        wait_for(&output, |line| line["envelope"]["type"] == "run.started");
    }
    let push = sink.lock().unwrap().clone().unwrap();
    push(oversized());
    let seen = wait_for(&output, |line| {
        line["id"] == 1 && line.get("event").is_some_and(|event| event != "envelope")
    });
    drop(feed);
    served.join().unwrap().unwrap();
    let ending = seen
        .into_iter()
        .rev()
        .find(|line| line["id"] == 1 && line["event"] != "envelope");
    ending.unwrap()
}

#[test]
fn an_unframeable_session_event_before_any_run_ends_the_subscription_as_failed_without_a_run() {
    let ending = ended_by_an_oversized_session_event(false);
    assert_eq!(ending["event"], "oxap-stream-failed", "{ending}");
    assert_eq!(ending.get("run_id"), None, "{ending}");
    let message = ending["message"].as_str().unwrap();
    assert!(message.starts_with("session event too large"), "{ending}");
}

#[test]
fn an_unframeable_session_event_after_run_events_reports_the_last_run_cursor() {
    let ending = ended_by_an_oversized_session_event(true);
    assert_eq!(ending["event"], "oxap-frame-limit", "{ending}");
    assert!(
        ending["run_id"].as_str().is_some_and(|run| !run.is_empty()),
        "{ending}"
    );
    assert!(
        ending["sequence"].as_u64().is_some_and(|at| at >= 1),
        "{ending}"
    );
}
