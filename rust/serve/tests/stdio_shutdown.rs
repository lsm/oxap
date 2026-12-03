mod support;

use std::io::{BufReader, Read};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::executor::block_on;
use oxap_adapter::{OpenRequest, SubmitRequest};
use oxap_protocol::{
    Message, MessageContent, MessageRole, MessageSubmitRequest, RequestedDeliveryMode,
};
use oxap_serve::stdio::{serve, StdioOptions, MIN_FRAME_LIMIT, SHUTDOWN_WINDOW};
use oxap_serve::{Hub, HubOptions, Registry};
use serde_json::Value;

struct Held(std::io::Cursor<Vec<u8>>);

impl Read for Held {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let read = self.0.read(buf)?;
        if read > 0 {
            return Ok(read);
        }
        loop {
            std::thread::park();
        }
    }
}

fn held_open(lines: &[&str]) -> BufReader<Held> {
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    BufReader::new(Held(std::io::Cursor::new(text.into_bytes())))
}

fn served_within(hub: Arc<Hub>, input: BufReader<Held>) -> Option<Vec<Value>> {
    Some(
        served_output(hub, input, StdioOptions::default())?
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect(),
    )
}

fn served_output(hub: Arc<Hub>, input: BufReader<Held>, options: StdioOptions) -> Option<String> {
    let output = support::Captured::default();
    let captured = output.clone();
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(serve(&hub, input, output, &options));
    });
    finished
        .recv_timeout(Duration::from_secs(10))
        .ok()?
        .unwrap();
    Some(String::from_utf8(captured.bytes()).unwrap())
}

fn with_a_run() -> (Arc<Hub>, oxap_protocol::RunId) {
    with_a_run_on(Hub::new(Registry::default_registry()))
}

fn submitted(session: &Arc<oxap_serve::HubSession>, text: &str) -> oxap_protocol::RunId {
    block_on(session.submit(SubmitRequest {
        request: MessageSubmitRequest {
            session_id: session.id().clone(),
            delivery: RequestedDeliveryMode::AUTO,
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text(text),
                ..Message::default()
            }],
            ..MessageSubmitRequest::default()
        },
        ..SubmitRequest::default()
    }))
    .unwrap()
    .run_id
    .unwrap()
}

fn with_a_run_on(hub: Hub) -> (Arc<Hub>, oxap_protocol::RunId) {
    let opened = block_on(hub.open(
        "memory",
        OpenRequest {
            session_id: "s".into(),
            ..OpenRequest::default()
        },
    ))
    .unwrap();
    let run = submitted(&opened.session, "run");
    (Arc::new(hub), run)
}

fn answer(lines: &[Value], id: i64) -> &Value {
    lines.iter().find(|line| line["id"] == id).unwrap()
}

#[test]
fn a_shutdown_with_nothing_running_stops_serving_with_input_still_open() {
    let hub = Arc::new(Hub::new(Registry::default_registry()));
    let answered = served_within(hub, held_open(&[r#"{"id":1,"op":"shutdown"}"#]))
        .expect("serve kept reading after the shutdown completed");
    let result = &answer(&answered, 1)["result"];
    assert_eq!(result["outcome"], "stopping", "{}", answered[0]);
    assert_eq!(result["active_runs"], serde_json::json!([]));
}

#[test]
fn a_shutdown_naming_no_mode_while_a_run_is_live_asks_the_host_to_choose() {
    let (hub, run) = with_a_run();
    let answered = served_within(
        hub,
        held_open(&[
            r#"{"id":1,"op":"shutdown","request":{}}"#,
            r#"{"id":2,"op":"shutdown","request":{"mode":"soon"}}"#,
            r#"{"id":3,"op":"shutdown","request":{"mode":"force"}}"#,
        ]),
    )
    .expect("serve kept reading after a forced shutdown");
    let chose = &answer(&answered, 1)["result"];
    assert_eq!(chose["outcome"], "choose", "{chose}");
    assert_eq!(chose["active_runs"][0]["run_id"], run.as_str());
    assert_eq!(answer(&answered, 2)["error"]["code"], "invalid_request");
    assert_eq!(answer(&answered, 3)["result"]["outcome"], "stopping");
}

#[test]
fn a_graceful_shutdown_refuses_new_work_and_stops_once_its_runs_settle() {
    let (hub, run) = with_a_run();
    let cancel = format!(
        r#"{{"id":3,"op":"cancel","session_id":"s","request":{{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"run.cancel.request","id":"cancel-1","session_id":"s","run_id":"{run}","payload":{{"session_id":"s","run_id":"{run}"}}}}}}"#,
        run = run.as_str()
    );
    let answered = served_within(
        hub,
        held_open(&[
            r#"{"id":1,"op":"shutdown","request":{"mode":"graceful"}}"#,
            r#"{"id":2,"op":"open","adapter":"memory","request":{}}"#,
            &cancel,
        ]),
    )
    .expect("serve kept reading after the graceful shutdown drained");
    let draining = &answer(&answered, 1)["result"];
    assert_eq!(draining["outcome"], "draining", "{draining}");
    assert_eq!(answer(&answered, 2)["error"]["code"], "shutting_down");
    assert_eq!(answer(&answered, 3)["ok"], true, "{}", answer(&answered, 3));
}

#[test]
fn a_graceful_shutdown_ends_a_subscription_without_waiting_out_its_window() {
    let (hub, run) = with_a_run();
    let cancel = format!(
        r#"{{"id":3,"op":"cancel","session_id":"s","request":{{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"run.cancel.request","id":"cancel-1","session_id":"s","run_id":"{run}","payload":{{"session_id":"s","run_id":"{run}"}}}}}}"#,
        run = run.as_str()
    );
    let started = Instant::now();
    let answered = served_within(
        hub,
        held_open(&[
            r#"{"id":1,"op":"events","session_id":"s"}"#,
            r#"{"id":2,"op":"shutdown","request":{"mode":"graceful"}}"#,
            &cancel,
        ]),
    )
    .expect("serve kept reading after the graceful shutdown drained");
    assert!(
        started.elapsed() < SHUTDOWN_WINDOW,
        "{:?}",
        started.elapsed()
    );
    assert!(
        answered
            .iter()
            .any(|line| line["envelope"]["type"] == "run.cancelled"),
        "{answered:?}"
    );
}

#[test]
fn a_graceful_drain_ends_serving_at_the_next_request_once_its_last_run_settles() {
    let (hub, run) = with_a_run();
    let cancel = format!(
        r#"{{"id":2,"op":"cancel","session_id":"s","request":{{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"run.cancel.request","id":"cancel-1","session_id":"s","run_id":"{run}","payload":{{"session_id":"s","run_id":"{run}"}}}}}}"#,
        run = run.as_str()
    );
    let mut lines = vec![
        r#"{"id":1,"op":"shutdown","request":{"mode":"graceful"}}"#.to_owned(),
        cancel,
    ];
    lines.extend((3..200).map(|id| format!(r#"{{"id":{id},"op":"sessions"}}"#)));
    let answered = support::in_turn(&hub, &lines, &StdioOptions::default());
    assert_eq!(answer(&answered, 2)["ok"], true, "{}", answer(&answered, 2));
    let late = answered
        .iter()
        .filter(|line| line["id"].as_i64().is_some_and(|id| id >= 3))
        .count();
    assert!(
        late <= 1,
        "{late} requests after the drain were still served"
    );
}

fn cancel_line(id: i64, run: &oxap_protocol::RunId) -> String {
    format!(
        r#"{{"id":{id},"op":"cancel","session_id":"s","request":{{"protocol":"oxap","version":"0.2","profile":"oxap.agent-control-core","type":"run.cancel.request","id":"cancel-{id}","session_id":"s","run_id":"{run}","payload":{{"session_id":"s","run_id":"{run}"}}}}}}"#,
        run = run.as_str()
    )
}

fn watched(hub: &Hub) -> mpsc::Receiver<Value> {
    watching(hub.subscribe(&"s".into()).unwrap())
}

fn watching(mut subscription: oxap_serve::Subscription) -> mpsc::Receiver<Value> {
    let (seen, watched) = mpsc::channel();
    std::thread::spawn(move || {
        while let Some(Ok(envelope)) = block_on(futures::StreamExt::next(&mut subscription)) {
            if seen.send(serde_json::to_value(&envelope).unwrap()).is_err() {
                return;
            }
        }
    });
    watched
}

fn settled(watched: &mpsc::Receiver<Value>, run: &oxap_protocol::RunId) -> Value {
    loop {
        let envelope = watched
            .recv_timeout(Duration::from_secs(10))
            .expect("the run never settled");
        let terminal = ["run.completed", "run.failed", "run.cancelled"]
            .contains(&envelope["type"].as_str().unwrap_or_default());
        if terminal && envelope["run_id"] == run.as_str() {
            return envelope;
        }
    }
}

#[test]
fn a_graceful_shutdown_holds_a_queued_prompt_that_the_next_reopen_redelivers() {
    let runs = Arc::new(oxap_binding::MemoryRuns::default());
    let (hub, running) = with_a_run_on(Hub::with_options(
        Registry::default_registry(),
        HubOptions {
            bindings: Some(Arc::new(oxap_binding::MemoryStore::default())),
            runs: Some(runs.clone()),
            ..HubOptions::default()
        },
    ));
    let queued = submitted(&hub.session(&"s".into()).unwrap(), "kept");
    let watched = watched(&hub);
    let answered = served_within(
        hub.clone(),
        held_open(&[
            r#"{"id":1,"op":"shutdown","request":{"mode":"graceful"}}"#,
            &cancel_line(2, &running),
        ]),
    )
    .expect("serve kept reading after the graceful shutdown drained");
    let draining = &answer(&answered, 1)["result"];
    assert_eq!(draining["outcome"], "draining", "{draining}");
    assert_eq!(
        draining["held"],
        serde_json::json!([{"session_id": "s", "run_id": queued.as_str()}]),
        "{draining}"
    );
    assert!(draining.get("lost").is_none(), "{draining}");
    let replayed =
        watching(block_on(hub.subscribe_after(&"s".into(), Some(running.clone()), 0)).unwrap());
    for watched in [&watched, &replayed] {
        let cancelled = settled(watched, &queued);
        assert_eq!(cancelled["type"], "run.cancelled", "{cancelled}");
        assert_eq!(
            cancelled["payload"]["settled_by"], "inferred",
            "{cancelled}"
        );
        assert_eq!(
            cancelled["payload"]["reason"], "held for the next start",
            "{cancelled}"
        );
    }

    block_on(hub.session(&"s".into()).unwrap().close()).unwrap();
    let reopened = block_on(hub.open(
        "memory",
        OpenRequest {
            session_id: "s".into(),
            reopen: true,
            ..OpenRequest::default()
        },
    ))
    .unwrap();
    let redelivered = reopened.state.recovery.unwrap().redelivered_runs;
    assert_eq!(redelivered.len(), 1, "{redelivered:?}");
    assert_eq!(redelivered[0].previous_run_id, queued);
    assert!(redelivered[0].run_id.is_some(), "{redelivered:?}");
}

#[test]
fn a_graceful_shutdown_without_a_run_store_reports_a_queued_prompt_lost() {
    let (hub, running) = with_a_run();
    let queued = submitted(&hub.session(&"s".into()).unwrap(), "gone");
    let answered = served_within(
        hub,
        held_open(&[
            r#"{"id":1,"op":"shutdown","request":{"mode":"graceful"}}"#,
            &cancel_line(2, &running),
        ]),
    )
    .expect("serve kept reading after the graceful shutdown drained");
    let draining = &answer(&answered, 1)["result"];
    assert_eq!(
        draining["lost"],
        serde_json::json!([{"session_id": "s", "run_id": queued.as_str()}]),
        "{draining}"
    );
    assert!(draining.get("held").is_none(), "{draining}");
}

#[test]
fn every_subscriber_hears_which_shutdown_began_and_what_it_held() {
    let (hub, _running) = with_a_run_on(Hub::with_options(
        Registry::default_registry(),
        HubOptions {
            bindings: Some(Arc::new(oxap_binding::MemoryStore::default())),
            runs: Some(Arc::new(oxap_binding::MemoryRuns::default())),
            ..HubOptions::default()
        },
    ));
    let queued = submitted(&hub.session(&"s".into()).unwrap(), "kept");
    let answered = served_within(
        hub,
        held_open(&[
            r#"{"id":1,"op":"events","session_id":"s"}"#,
            r#"{"id":2,"op":"shutdown","request":{"mode":"graceful"}}"#,
            r#"{"id":3,"op":"shutdown","request":{"mode":"graceful"}}"#,
            r#"{"id":4,"op":"shutdown","request":{"mode":"force"}}"#,
        ]),
    )
    .expect("serve kept reading after a forced shutdown");
    let started: Vec<&Value> = answered
        .iter()
        .map(|line| &line["envelope"])
        .filter(|envelope| envelope["type"] == "endpoint.shutdown.started")
        .collect();
    assert_eq!(started.len(), 2, "{answered:?}");
    assert_eq!(
        started[0]["payload"],
        serde_json::json!({"mode": "graceful", "held": [{"session_id": "s", "run_id": queued.as_str()}]}),
        "{answered:?}"
    );
    assert_eq!(
        started[1]["payload"],
        serde_json::json!({"mode": "force"}),
        "{answered:?}"
    );
    for envelope in started {
        assert!(envelope.get("sequence").is_none(), "{envelope}");
        assert!(envelope.get("session_id").is_none(), "{envelope}");
    }
}

#[test]
fn a_shutdown_announcement_drops_the_held_list_to_fit() {
    let hub = Arc::new(Hub::with_options(
        Registry::default_registry(),
        HubOptions {
            bindings: Some(Arc::new(oxap_binding::MemoryStore::default())),
            runs: Some(Arc::new(oxap_binding::MemoryRuns::default())),
            ..HubOptions::default()
        },
    ));
    for id in ["b".repeat(100), "watch".into()] {
        let opened = block_on(hub.open(
            "memory",
            OpenRequest {
                session_id: id.as_str().into(),
                ..OpenRequest::default()
            },
        ))
        .unwrap();
        if id != "watch" {
            submitted(&opened.session, "run");
            submitted(&opened.session, "queued");
        }
    }
    let output = served_output(
        hub,
        held_open(&[
            r#"{"id":1,"op":"events","session_id":"watch"}"#,
            r#"{"id":2,"op":"shutdown","request":{"mode":"graceful"}}"#,
            r#"{"id":3,"op":"shutdown","request":{"mode":"force"}}"#,
        ]),
        StdioOptions {
            frame_limit: MIN_FRAME_LIMIT,
            ..StdioOptions::default()
        },
    )
    .expect("serve kept reading after a forced shutdown");
    let mut announcements = Vec::new();
    for line in output.lines() {
        assert!(line.len() <= MIN_FRAME_LIMIT, "{line}");
        let value: Value = serde_json::from_str(line).unwrap();
        if value["id"] == 1 && value.get("event").is_some() {
            assert_eq!(value["event"], "envelope", "{line}");
            assert_eq!(
                value["envelope"]["type"], "endpoint.shutdown.started",
                "{line}"
            );
            announcements.push(value["envelope"]["payload"].clone());
        }
    }
    assert_eq!(
        announcements,
        [
            serde_json::json!({"mode": "graceful"}),
            serde_json::json!({"mode": "force"})
        ],
        "{output}"
    );
}
