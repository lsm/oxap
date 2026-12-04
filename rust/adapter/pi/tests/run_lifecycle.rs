#![cfg(unix)]

use std::time::{Duration, Instant};

use oxap_adapter_pi::client::Client;
use oxap_adapter_pi::lifecycle::{LifecycleNotice, RunLifecycle};
use oxap_adapter_pi::native::Event;
use oxap_adapter_pi::process::{Process, ProcessConfig};
use oxap_adapter_pi::rpc::{decode_frame, Frame, Inbound};

fn event(line: &str) -> Event {
    match decode_frame(line).unwrap() {
        Frame::Event(event) => event,
        _ => panic!("expected an event"),
    }
}

#[test]
fn settlement_uses_only_the_nonretrying_end_from_the_rpc_process() {
    let fixture = r#"read line
printf '%s\n' '{"type":"response","id":"req_1","command":"get_state","success":true,"data":{"sessionId":"s","thinkingLevel":"off","steeringMode":"all","followUpMode":"all"}}'
printf '%s\n' '{"type":"turn_end","message":null,"toolResults":[]}' '{"type":"agent_start"}' '{"type":"agent_end","messages":[],"willRetry":true}' '{"type":"agent_end","messages":[{"role":"assistant"}],"willRetry":false}' '{"type":"agent_settled"}' '{"type":"agent_settled"}'
while IFS= read -r line; do :; done"#;
    let launch = ProcessConfig {
        path: "/bin/sh".into(),
        args: vec!["-c".into(), fixture.into()],
        env: Some(vec!["PATH=/usr/bin:/bin".into()]),
        ..ProcessConfig::default()
    };
    let (process, _) =
        Process::start(&launch, Some(Instant::now() + Duration::from_secs(4))).unwrap();
    let inbound = process.inbound();
    let mut lifecycle = RunLifecycle::default();
    let mut seen = Vec::new();
    for _ in 0..6 {
        let Inbound::Event(event) = inbound.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!("expected an event from Pi");
        };
        for notice in lifecycle.observe(event) {
            seen.push(match notice {
                LifecycleNotice::Started => "started",
                LifecycleNotice::Event(event) => {
                    assert_eq!(event.kind, "turn_end");
                    "turn_end"
                }
                LifecycleNotice::Retrying => "retrying",
                LifecycleNotice::Settled(Some(messages)) => {
                    assert_eq!(messages.len(), 1);
                    assert_eq!(messages[0].get(), r#"{"role":"assistant"}"#);
                    "settled"
                }
                other => panic!("unexpected notice {other:?}"),
            });
        }
    }
    process.close().unwrap();
    assert_eq!(seen, ["started", "turn_end", "retrying", "settled"]);
}

#[test]
fn settling_before_start_and_starting_twice_are_terminal_defects() {
    for (first, second) in [
        (None, r#"{"type":"agent_settled"}"#),
        (
            Some(r#"{"type":"agent_start"}"#),
            r#"{"type":"agent_start"}"#,
        ),
    ] {
        let mut lifecycle = RunLifecycle::default();
        if let Some(first) = first {
            assert!(matches!(
                lifecycle.observe(event(first)).as_slice(),
                [LifecycleNotice::Started]
            ));
        }
        assert!(matches!(
            lifecycle.observe(event(second)).as_slice(),
            [LifecycleNotice::Failed {
                code: "pi_invalid_lifecycle",
                ..
            }]
        ));
        assert!(lifecycle
            .observe(event(r#"{"type":"agent_start"}"#))
            .is_empty());
    }
}

#[test]
fn a_retry_clears_an_earlier_end_and_a_malformed_end_stops_the_reducer() {
    let mut lifecycle = RunLifecycle::default();
    lifecycle.observe(event(r#"{"type":"agent_start"}"#));
    lifecycle.observe(event(
        r#"{"type":"agent_end","messages":[],"willRetry":false}"#,
    ));
    assert!(matches!(
        lifecycle
            .observe(event(
                r#"{"type":"agent_end","messages":null,"willRetry":true}"#
            ))
            .as_slice(),
        [LifecycleNotice::Retrying]
    ));
    assert!(matches!(
        lifecycle
            .observe(event(r#"{"type":"agent_settled"}"#))
            .as_slice(),
        [LifecycleNotice::Settled(None)]
    ));

    let mut lifecycle = RunLifecycle::default();
    lifecycle.observe(event(r#"{"type":"agent_start"}"#));
    assert!(matches!(
        lifecycle
            .observe(event(
                r#"{"type":"agent_end","messages":false,"willRetry":true}"#
            ))
            .as_slice(),
        [LifecycleNotice::Failed {
            code: "pi_invalid_event",
            ..
        }]
    ));
}

#[test]
fn recorded_pi_runs_hold_the_final_candidate_through_settlement() {
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(&oxap_adapter_pi::adapter::pin().corpus);
    for (case, expected, retries) in [
        ("completed-text", "hello", 0),
        ("retry-compaction", "recovered", 1),
    ] {
        let mut lifecycle = RunLifecycle::default();
        let mut notices = lifecycle.observe(event(r#"{"type":"agent_start"}"#));
        let native = std::fs::read_to_string(corpus.join(case).join("native.jsonl")).unwrap();
        for line in native.lines() {
            let frame: serde_json::Value = serde_json::from_str(line).unwrap();
            notices.extend(lifecycle.observe(event(&frame["raw"].to_string())));
        }
        assert!(matches!(notices.first(), Some(LifecycleNotice::Started)));
        assert_eq!(
            notices
                .iter()
                .filter(|notice| matches!(notice, LifecycleNotice::Retrying))
                .count(),
            retries
        );
        let mut settlements = notices.into_iter().filter_map(|notice| match notice {
            LifecycleNotice::Settled(candidate) => Some(candidate.unwrap()),
            LifecycleNotice::Failed { code, message } => panic!("{code}: {message}"),
            _ => None,
        });
        let messages = settlements.next().unwrap();
        let message: serde_json::Value =
            serde_json::from_str(messages.last().unwrap().get()).unwrap();
        assert_eq!(message["content"][0]["text"], expected, "{case}");
        assert!(settlements.next().is_none(), "{case}");
        println!("{case}: started=1 settled=1 text={expected}");
    }
}
