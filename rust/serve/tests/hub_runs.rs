use std::sync::Arc;

use futures::executor::block_on;
use futures::{FutureExt, StreamExt};
use oxap_adapter::memory::{Config, Memory};
use oxap_adapter::{OpenRequest, SubmitRequest};
use oxap_binding::{MemoryRuns, MemoryStore, RunAction, RunRecord, Runs};
use oxap_protocol::{
    Envelope, EnvelopeType, InterruptedRun, Message, MessageContent, MessageRole,
    MessageSubmitRequest, RequestedDeliveryMode, RunId, RunStatus, SessionStatus,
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

#[test]
fn a_reopen_settles_the_run_a_restart_cut_off_and_reports_it_interrupted() {
    let runs = Arc::new(MemoryRuns::default());
    let mut registry = Registry::new();
    registry
        .register("memory", Arc::new(Memory::new(Config::default())))
        .unwrap();
    let hub = Hub::with_options(
        registry,
        HubOptions {
            bindings: Some(Arc::new(MemoryStore::default())),
            runs: Some(runs.clone()),
            ..HubOptions::default()
        },
    );
    let open = |reopen: bool| {
        block_on(hub.open(
            "memory",
            OpenRequest {
                session_id: "session-cut".into(),
                reopen,
                ..OpenRequest::default()
            },
        ))
        .unwrap()
    };
    block_on(open(false).session.close()).unwrap();
    for (action, run_id, request) in [
        (RunAction::Admitted, "run-cut", ""),
        (RunAction::Started, "run-cut", ""),
        (RunAction::Admitted, "run-kept", "{}"),
    ] {
        runs.append_run(RunRecord {
            action,
            session_id: "session-cut".into(),
            run_id: run_id.into(),
            request: request.into(),
            ..RunRecord::default()
        })
        .unwrap();
    }

    let state = open(true).state;
    let recovery = state.recovery.unwrap();
    assert!(recovery.recovered);
    assert_eq!(
        recovery.interrupted_runs,
        [InterruptedRun {
            run_id: "run-cut".into(),
            cause: "restart".into(),
            settled_by: "inferred".into(),
        }]
    );
    assert!(state
        .active_runs
        .iter()
        .all(|active| active.run_id.as_str() != "run-cut"));
    let left: Vec<String> = runs
        .open_runs("session-cut")
        .unwrap()
        .into_iter()
        .map(|run| run.run_id)
        .collect();
    assert_eq!(left, ["run-kept"]);
}

#[test]
fn a_reopen_redelivers_a_queued_prompt_under_a_new_run_id_recorded_started_but_published_after_the_response(
) {
    let runs = Arc::new(MemoryRuns::default());
    let mut registry = Registry::new();
    registry
        .register("memory", Arc::new(Memory::new(Config::default())))
        .unwrap();
    let hub = Hub::with_options(
        registry,
        HubOptions {
            bindings: Some(Arc::new(MemoryStore::default())),
            runs: Some(runs.clone()),
            ..HubOptions::default()
        },
    );
    let open = |reopen: bool| {
        block_on(hub.open(
            "memory",
            OpenRequest {
                session_id: "session-kept".into(),
                reopen,
                ..OpenRequest::default()
            },
        ))
        .unwrap()
    };
    block_on(open(false).session.close()).unwrap();
    let prompt = serde_json::to_string(&MessageSubmitRequest {
        session_id: "session-kept".into(),
        delivery: RequestedDeliveryMode::AUTO,
        messages: vec![Message {
            role: MessageRole::USER,
            content: MessageContent::from_text("kept"),
            ..Message::default()
        }],
        ..MessageSubmitRequest::default()
    })
    .unwrap();
    for (action, run_id, request) in [
        (RunAction::Admitted, "run-cut", ""),
        (RunAction::Started, "run-cut", ""),
        (RunAction::Admitted, "run-kept", prompt.as_str()),
    ] {
        runs.append_run(RunRecord {
            action,
            session_id: "session-kept".into(),
            run_id: run_id.into(),
            request: request.into(),
            ..RunRecord::default()
        })
        .unwrap();
    }

    let opened = open(true);
    let mut watcher = hub.subscribe(opened.session.id()).unwrap();
    let state = opened.state.clone();
    let recovery = state.recovery.unwrap();
    assert_eq!(recovery.redelivered_runs.len(), 1, "{recovery:?}");
    let carried = &recovery.redelivered_runs[0];
    let carrier = carried.run_id.clone().unwrap();
    assert_eq!(carried.previous_run_id.as_str(), "run-kept");
    assert_eq!(carried.root_run_id.as_str(), "run-kept");
    assert_ne!(carrier.as_str(), "run-kept");
    assert!(!carried.withdrawn);
    assert_eq!(state.status, SessionStatus::QUEUED);
    assert_eq!(state.active_runs.len(), 1, "{:?}", state.active_runs);
    assert_eq!(state.active_runs[0].run_id, carrier);
    assert_eq!(state.active_runs[0].status, RunStatus::QUEUED);
    assert_eq!(state.active_runs[0].queue_position, Some(1));
    assert!(runs
        .open_runs("session-kept")
        .unwrap()
        .iter()
        .all(|run| run.run_id != "run-kept" && run.run_id != "run-cut"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !runs
        .open_runs("session-kept")
        .unwrap()
        .iter()
        .any(|run| run.run_id == carrier.as_str() && run.started)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the held run was never recorded started"
        );
        std::thread::yield_now();
    }
    assert!(watcher.next().now_or_never().is_none());
    opened.held.release();
    until(&mut watcher, |envelope| {
        envelope.run_id.as_ref() == Some(&carrier)
            && envelope.envelope_type == EnvelopeType::RUN_STARTED
    });
}
