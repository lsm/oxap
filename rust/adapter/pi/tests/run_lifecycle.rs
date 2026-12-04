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
printf '%s\n' '{"type":"turn_end","message":null,"toolResults":[]}' '{"type":"agent_start"}' '{"type":"agent_end","messages":[],"willRetry":true}' '{"type":"agent_end","messages":[],"willRetry":false}' '{"type":"agent_settled"}' '{"type":"agent_settled"}'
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
                LifecycleNotice::Settled(Some(candidate)) => {
                    let value: serde_json::Value = serde_json::from_str(&candidate.raw).unwrap();
                    assert_eq!(value["willRetry"], false);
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
