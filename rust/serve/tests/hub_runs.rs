use std::sync::Arc;

use futures::executor::block_on;
use futures::StreamExt;
use oxap_adapter::memory::{Config, Memory};
use oxap_adapter::{OpenRequest, SubmitRequest};
use oxap_binding::{MemoryRuns, Runs};
use oxap_protocol::{
    Envelope, EnvelopeType, Message, MessageContent, MessageRole, MessageSubmitRequest,
    RequestedDeliveryMode, RunId,
};
use oxap_serve::{Hub, HubOptions, Registry, Subscription};

fn until(subscription: &mut Subscription, stop: impl Fn(&Envelope) -> bool) {
    while !stop(&block_on(subscription.next()).unwrap().unwrap()) {}
}

#[test]
fn the_hub_records_a_running_run_and_a_queued_prompt_until_each_settles() {
    let runs = Arc::new(MemoryRuns::default());
    let mut registry = Registry::new();
    registry
        .register("memory", Arc::new(Memory::new(Config::default())))
        .unwrap();
    let hub = Hub::with_options(
        registry,
        HubOptions {
            runs: Some(runs.clone()),
            ..HubOptions::default()
        },
    );
    let session = block_on(hub.open(
        "memory",
        OpenRequest {
            session_id: "session-runs".into(),
            ..OpenRequest::default()
        },
    ))
    .unwrap()
    .session;
    let mut watcher = hub.subscribe(session.id()).unwrap();
    let submit = |delivery: RequestedDeliveryMode, text: &str| -> RunId {
        let request = SubmitRequest {
            request: MessageSubmitRequest {
                session_id: "session-runs".into(),
                delivery,
                messages: vec![Message {
                    role: MessageRole::USER,
                    content: MessageContent::from_text(text),
                    ..Message::default()
                }],
                ..MessageSubmitRequest::default()
            },
            ..SubmitRequest::default()
        };
        block_on(session.submit(request)).unwrap().run_id.unwrap()
    };
    let running = submit(RequestedDeliveryMode::AUTO, "first");
    until(&mut watcher, |envelope| {
        envelope.envelope_type == EnvelopeType::ACTION_PERMISSION_REQUESTED
    });
    let queued = submit(RequestedDeliveryMode::QUEUE, "second");

    let open = runs.open_runs("session-runs").unwrap();
    let ids: Vec<&str> = open.iter().map(|run| run.run_id.as_str()).collect();
    assert_eq!(ids, [running.as_str(), queued.as_str()]);
    assert!(open[0].started && open[0].request.is_empty(), "{open:?}");
    let kept: MessageSubmitRequest = serde_json::from_str(&open[1].request).unwrap();
    assert!(!open[1].started, "{open:?}");
    assert_eq!(kept.messages[0].content.text().as_deref(), Some("second"));

    for run in [&queued, &running] {
        assert!(block_on(session.cancel(run.clone())).unwrap().accepted);
        until(&mut watcher, |envelope| {
            envelope.run_id.as_ref() == Some(run)
                && envelope.envelope_type == EnvelopeType::RUN_CANCELLED
        });
    }
    assert_eq!(runs.open_runs("session-runs").unwrap(), []);
}
