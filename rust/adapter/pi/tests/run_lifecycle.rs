#![cfg(unix)]

use std::time::{Duration, Instant};

use oxap_adapter::runtime::Runtime;
use oxap_adapter_pi::client::Client;
use oxap_adapter_pi::events::RunEvents;
use oxap_adapter_pi::lifecycle::{LifecycleNotice, RunLifecycle};
use oxap_adapter_pi::native::Event;
use oxap_adapter_pi::process::{Process, ProcessConfig};
use oxap_adapter_pi::rpc::{decode_frame, Frame, Inbound};
use oxap_adapter_pi::settlement::{RunSettlement, Settlement};
use oxap_protocol::{Envelope, EnvelopeType, RunCompletedPayload, RunFailedPayload};

fn projection() -> RunEvents {
    RunEvents::new("session".into(), "run".into(), Runtime::default())
}

fn assert_run_envelopes(envelopes: &[Envelope], types: &[EnvelopeType]) {
    assert_eq!(
        envelopes
            .iter()
            .map(|event| event.envelope_type.clone())
            .collect::<Vec<_>>(),
        types,
    );
    for (index, event) in envelopes.iter().enumerate() {
        assert_eq!(event.sequence, Some(index as u64 + 1));
        assert_eq!(event.session_id.as_ref().unwrap().as_str(), "session");
        assert_eq!(event.run_id.as_ref().unwrap().as_str(), "run");
        assert!(!event.id.as_str().is_empty());
        assert!(event.timestamp_ms.is_some());
    }
}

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
printf '%s\n' '{"type":"turn_end","message":null,"toolResults":[]}' '{"type":"agent_start"}' '{"type":"agent_end","messages":[],"willRetry":true}' '{"type":"agent_end","messages":[{"role":"assistant","api":"a","provider":"p","model":"m","usage":{},"stopReason":"stop","timestamp":1,"content":"from Pi"}],"willRetry":false}' '{"type":"agent_settled"}' '{"type":"agent_settled"}'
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
    let mut reducer = RunSettlement::default();
    let mut outcomes = Vec::new();
    let mut events = projection();
    let mut envelopes = Vec::new();
    for _ in 0..6 {
        let Inbound::Event(event) = inbound.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!("expected an event from Pi");
        };
        envelopes.extend(events.observe(event.clone()).unwrap());
        for notice in lifecycle.observe(event) {
            seen.push(match &notice {
                LifecycleNotice::Started => "started",
                LifecycleNotice::Event(event) => {
                    assert_eq!(event.kind, "turn_end");
                    "turn_end"
                }
                LifecycleNotice::Retrying => "retrying",
                LifecycleNotice::Settled(Some(_)) => "settled",
                other => panic!("unexpected notice {other:?}"),
            });
            outcomes.extend(reducer.observe(notice, false));
        }
    }
    process.close().unwrap();
    assert_eq!(seen, ["started", "turn_end", "retrying", "settled"]);
    let [Settlement::Completed(message)] = outcomes.as_slice() else {
        panic!("expected one completion, got {outcomes:?}");
    };
    assert_eq!(message.content.get(), r#""from Pi""#);
    assert_run_envelopes(
        &envelopes,
        &[EnvelopeType::RUN_STARTED, EnvelopeType::RUN_COMPLETED],
    );
    let completed: RunCompletedPayload = envelopes[1].decode_payload().unwrap();
    assert_eq!(completed.stop_reason, "stop");
    assert_eq!(
        completed.final_response.content.text().as_deref(),
        Some("from Pi")
    );
    println!("fixture Pi process: closed=1 sequence=1,2 completed=1 text=from Pi");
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
        let start = event(r#"{"type":"agent_start"}"#);
        let mut notices = lifecycle.observe(start.clone());
        let mut projected = projection();
        let mut envelopes = projected.observe(start).unwrap();
        let native = std::fs::read_to_string(corpus.join(case).join("native.jsonl")).unwrap();
        for line in native.lines() {
            let frame: serde_json::Value = serde_json::from_str(line).unwrap();
            let event = event(&frame["raw"].to_string());
            envelopes.extend(projected.observe(event.clone()).unwrap());
            notices.extend(lifecycle.observe(event));
        }
        assert!(matches!(notices.first(), Some(LifecycleNotice::Started)));
        assert_eq!(
            notices
                .iter()
                .filter(|notice| matches!(notice, LifecycleNotice::Retrying))
                .count(),
            retries
        );
        let mut reducer = RunSettlement::default();
        let mut settlements = notices
            .into_iter()
            .filter_map(|notice| reducer.observe(notice, false));
        let Some(Settlement::Completed(message)) = settlements.next() else {
            panic!("{case}: expected a completed run");
        };
        let content: serde_json::Value = serde_json::from_str(message.content.get()).unwrap();
        assert_eq!(content[0]["text"], expected, "{case}");
        assert!(settlements.next().is_none(), "{case}");
        assert_run_envelopes(
            &envelopes,
            &[EnvelopeType::RUN_STARTED, EnvelopeType::RUN_COMPLETED],
        );
        let completed: RunCompletedPayload = envelopes[1].decode_payload().unwrap();
        let expected_frames: Vec<serde_json::Value> = serde_json::from_reader(
            std::fs::File::open(corpus.join(case).join("expected-oxap.json")).unwrap(),
        )
        .unwrap();
        let reference = expected_frames
            .iter()
            .find(|frame| frame["type"] == "run.completed")
            .unwrap();
        assert_eq!(
            serde_json::to_value(completed.final_response.content).unwrap(),
            reference["payload"]["final_response"]["content"],
            "{case}"
        );
        println!("{case}: sequence=1,2 started=1 completed=1 text={expected}");
    }
}

fn run_settlement(frames: &[&str], cancel_intent: bool) -> Vec<Settlement> {
    let mut lifecycle = RunLifecycle::default();
    lifecycle.observe(event(r#"{"type":"agent_start"}"#));
    let mut reducer = RunSettlement::default();
    frames
        .iter()
        .flat_map(|line| lifecycle.observe(event(line)))
        .filter_map(|notice| reducer.observe(notice, cancel_intent))
        .collect()
}

#[test]
fn the_latest_assistant_in_the_terminal_candidate_takes_precedence() {
    let outcomes = run_settlement(
        &[
            r#"{"type":"message_end","message":{"role":"assistant","api":"a","provider":"p","model":"m","usage":{},"stopReason":"stop","timestamp":1,"content":"fallback"}}"#,
            r#"{"type":"agent_end","willRetry":false,"messages":[{"role":"assistant","api":"a","provider":"p","model":"m","usage":{},"stopReason":"stop","timestamp":2,"content":"first"},{"role":"assistant","api":"a","provider":"p","model":"m","usage":{},"stopReason":"","timestamp":3,"content":"last"},{"role":"toolResult","toolCallId":"t","toolName":"read","content":[],"isError":false,"timestamp":4}]}"#,
            r#"{"type":"agent_settled"}"#,
        ],
        false,
    );
    let [Settlement::Completed(message)] = outcomes.as_slice() else {
        panic!("expected one completion, got {outcomes:?}");
    };
    assert_eq!(message.content.get(), r#""last""#);
    assert_eq!(message.stop_reason, "end_turn");
}

#[test]
fn retry_discards_the_earlier_message_end_and_needs_a_new_terminal_candidate() {
    let fallback = r#"{"type":"message_end","message":{"role":"assistant","api":"a","provider":"p","model":"m","usage":{},"stopReason":"stop","timestamp":1,"content":"fallback"}}"#;
    let terminal = r#"{"type":"agent_end","willRetry":false,"messages":[]}"#;
    let retry = r#"{"type":"agent_end","willRetry":true,"messages":[]}"#;
    let settled = r#"{"type":"agent_settled"}"#;
    let outcomes = run_settlement(&[fallback, terminal, settled], false);
    let [Settlement::Completed(message)] = outcomes.as_slice() else {
        panic!("expected one completion, got {outcomes:?}");
    };
    assert_eq!(message.content.get(), r#""fallback""#);
    for (frames, code) in [
        (vec![fallback, settled], "pi_missing_agent_end"),
        (
            vec![fallback, retry, terminal, settled],
            "pi_missing_final_message",
        ),
    ] {
        let outcomes = run_settlement(&frames, false);
        assert!(
            matches!(
                outcomes.as_slice(),
                [Settlement::Failed { code: actual, .. }] if *actual == code
            ),
            "{outcomes:?}"
        );
    }
}

#[test]
fn aborted_settlement_needs_cancel_intent_and_agent_errors_keep_their_message() {
    let end = r#"{"type":"agent_end","willRetry":false,"messages":[{"role":"assistant","api":"a","provider":"p","model":"m","usage":{},"stopReason":"aborted","errorMessage":"interrupted","timestamp":1,"content":[]}]}"#;
    let settled = r#"{"type":"agent_settled","aborted":true}"#;
    assert!(matches!(
        run_settlement(&[end, settled], true).as_slice(),
        [Settlement::Cancelled]
    ));
    assert!(matches!(
        run_settlement(&[end, settled], false).as_slice(),
        [Settlement::Failed { code: "pi_agent_failed", message, .. }] if message == "interrupted"
    ));
    assert!(matches!(
        run_settlement(&[settled], true).as_slice(),
        [Settlement::Cancelled]
    ));
}

#[test]
fn malformed_message_ends_and_candidates_end_the_run_once() {
    let settled = r#"{"type":"agent_settled"}"#;
    let terminal = r#"{"type":"agent_end","willRetry":false,"messages":[]}"#;
    let bad_message_end = r#"{"type":"message_end","message":{"role":"assistant"}}"#;
    let bad_candidate = r#"{"type":"agent_end","willRetry":false,"messages":[{"role":"assistant","api":"a","provider":"p","model":"m","usage":{},"stopReason":"stop","timestamp":"yesterday","content":[]}]}"#;
    for (frames, code) in [
        (
            [bad_message_end, terminal, settled],
            "pi_invalid_message_end",
        ),
        (
            [bad_candidate, settled, settled],
            "pi_invalid_final_message",
        ),
    ] {
        let outcomes = run_settlement(&frames, false);
        assert!(
            matches!(
                outcomes.as_slice(),
                [Settlement::Failed { code: actual, .. }] if *actual == code
            ),
            "{outcomes:?}"
        );
    }
}

#[test]
fn message_durations_must_be_numbers_or_null() {
    let settled = r#"{"type":"agent_settled"}"#;
    for duration in ["12.5", "null", r#""slow""#, "{}"] {
        let assistant = format!(
            r#"{{"role":"assistant","api":"a","provider":"p","model":"m","usage":{{}},"stopReason":"stop","timestamp":1,"content":[],"durationMs":{duration}}}"#
        );
        let tool_result = format!(
            r#"{{"role":"toolResult","toolCallId":"t","toolName":"read","content":[],"isError":false,"timestamp":2,"durationMs":{duration}}}"#
        );
        let message_end = format!(r#"{{"type":"message_end","message":{assistant}}}"#);
        let fallback = r#"{"type":"agent_end","willRetry":false,"messages":[]}"#;
        let candidate = format!(
            r#"{{"type":"agent_end","willRetry":false,"messages":[{assistant},{tool_result}]}}"#
        );
        for (frames, code) in [
            (
                vec![message_end.as_str(), fallback, settled],
                "pi_invalid_message_end",
            ),
            (
                vec![candidate.as_str(), settled],
                "pi_invalid_final_message",
            ),
        ] {
            let outcomes = run_settlement(&frames, false);
            if matches!(duration, "12.5" | "null") {
                assert!(matches!(outcomes.as_slice(), [Settlement::Completed(_)]));
            } else {
                assert!(
                    matches!(outcomes.as_slice(), [Settlement::Failed { code: actual, .. }] if *actual == code),
                    "{duration}: {outcomes:?}"
                );
            }
        }
    }
}

#[test]
fn malformed_native_blocks_fail_at_the_correct_message_boundary() {
    use serde_json::json;

    let settled = r#"{"type":"agent_settled"}"#;
    let fallback = r#"{"type":"agent_end","willRetry":false,"messages":[]}"#;
    for block in [
        json!(false),
        json!({"type":"bogus"}),
        json!({"type":"text","TEXT":"missing canonical text"}),
        json!({"type":"text","text":"visible","textSIGNATURE":7}),
        json!({"type":"thinking","thinking":"plan","redacted":"yes"}),
        json!({"type":"toolCall","id":"t","name":"read"}),
        json!({"type":"toolCall","id":"t","name":"read","arguments":{},"namespace":4}),
        json!({"type":"image","data":"image","mimeType":"image/png"}),
    ] {
        let assistant = json!({
            "role":"assistant","api":"a","provider":"p","model":"m","usage":{},
            "stopReason":"stop","timestamp":1,"content":[block]
        });
        let message_end = json!({"type":"message_end","message":assistant}).to_string();
        let candidate = json!({
            "type":"agent_end","willRetry":false,"messages":[assistant]
        })
        .to_string();
        for (frames, expected_code) in [
            (
                [message_end.as_str(), fallback, settled],
                "pi_invalid_message_end",
            ),
            (
                [candidate.as_str(), settled, settled],
                "pi_invalid_final_message",
            ),
        ] {
            let outcomes = run_settlement(&frames, false);
            assert!(
                matches!(outcomes.as_slice(), [Settlement::Failed { code, .. }] if *code == expected_code),
                "{block}: {outcomes:?}"
            );
        }
    }
}

#[test]
fn terminal_messages_validate_content_for_each_role_and_preserve_native_blocks() {
    use serde_json::json;

    let assistant = json!({
        "role":"assistant","api":"a","provider":"p","model":"m","usage":{},
        "stopReason":"stop","timestamp":1,"content":[
            {"type":"text","text":"answer","TEXTSIGNATURE":null},
            {"type":"thinking","thinking":"plan","redacted":false},
            {"type":"toolCall","id":"t","name":"read","arguments":{"file":"example"}}
        ]
    });
    let image = json!({"type":"image","data":"image","mimeType":"image/png"});
    let user = json!({"role":"user","timestamp":1,"content":[image]});
    let system = json!({"role":"system","timestamp":1,"content":[{"type":"text","text":null}]});
    let tool_result = json!({
        "role":"toolResult","toolCallId":"t","toolName":"read",
        "timestamp":1,"isError":false,"content":[image]
    });
    let settled = r#"{"type":"agent_settled"}"#;
    let candidate = json!({
        "type":"agent_end","willRetry":false,"messages":[assistant,user,system,tool_result]
    })
    .to_string();
    let outcomes = run_settlement(
        &[
            r#"{"type":"tool_execution_start","toolCallId":"t","toolName":"read","args":{}}"#,
            r#"{"type":"tool_execution_end","toolCallId":"t","toolName":"read","result":{},"isError":false}"#,
            &candidate,
            settled,
        ],
        false,
    );
    let [Settlement::Completed(message)] = outcomes.as_slice() else {
        panic!("expected one completion, got {outcomes:?}");
    };
    let content: serde_json::Value = serde_json::from_str(message.content.get()).unwrap();
    assert_eq!(content, assistant["content"]);

    for invalid in [
        json!({"role":"user","timestamp":1,"content":[{"type":"thinking","thinking":"x"}]}),
        json!({"role":"system","timestamp":1,"content":[image]}),
        json!({"role":"toolResult","toolCallId":"t","toolName":"read","timestamp":1,"isError":false,
               "content":[{"type":"image","data":"image"}]}),
    ] {
        let candidate = json!({
            "type":"agent_end","willRetry":false,"messages":[assistant,invalid]
        })
        .to_string();
        let outcomes = run_settlement(&[&candidate, settled], false);
        assert!(
            matches!(
                outcomes.as_slice(),
                [Settlement::Failed {
                    code: "pi_invalid_final_message",
                    ..
                }]
            ),
            "{invalid}: {outcomes:?}"
        );
    }
}

#[test]
fn final_tool_calls_require_the_run_tool_identity() {
    let start = r#"{"type":"tool_execution_start","toolCallId":"t","toolName":"read","args":{}}"#;
    let end = r#"{"type":"tool_execution_end","toolCallId":"t","toolName":"read","result":{},"isError":false}"#;
    let settled = r#"{"type":"agent_settled"}"#;
    for (id, name) in [("missing", "read"), ("t", "write")] {
        let candidate = serde_json::json!({
            "type":"agent_end","willRetry":false,"messages":[{
                "role":"assistant","api":"a","provider":"p","model":"m","usage":{},
                "stopReason":"stop","timestamp":1,"content":[
                    {"type":"toolCall","id":id,"name":name,"arguments":{}}
                ]
            }]
        })
        .to_string();
        let outcomes = run_settlement(&[start, end, &candidate, settled], false);
        assert!(
            matches!(
                outcomes.as_slice(),
                [Settlement::Failed {
                    code: "pi_invalid_final_message",
                    ..
                }]
            ),
            "{id}/{name}: {outcomes:?}"
        );
    }
}

#[test]
fn tool_events_require_one_matching_active_start() {
    let start = r#"{"type":"tool_execution_start","toolCallId":"t","toolName":"read","args":{}}"#;
    let update = r#"{"type":"tool_execution_update","toolCallId":"t","toolName":"write","args":{},"partialResult":{}}"#;
    let end = r#"{"type":"tool_execution_end","toolCallId":"t","toolName":"read","result":{},"isError":false}"#;
    let settled = r#"{"type":"agent_settled"}"#;
    for frames in [
        vec![start, start, settled],
        vec![start, update, settled],
        vec![end, settled],
        vec![start, end, end, settled],
    ] {
        let outcomes = run_settlement(&frames, false);
        assert!(
            matches!(
                outcomes.as_slice(),
                [Settlement::Failed {
                    code: "pi_invalid_tool_lifecycle",
                    ..
                }]
            ),
            "{frames:?}: {outcomes:?}"
        );
    }
}

#[test]
fn protocol_events_preserve_final_blocks_and_refuse_invalid_terminals_once() {
    use serde_json::json;

    let assistant = |content| {
        json!({
            "role":"assistant","api":"a","provider":"p","model":"m","usage":{},
            "stopReason":"stop","timestamp":1,"content":content
        })
    };
    for (content, expected) in [
        (
            json!([{"type":"thinking","thinking":"plan"},{"type":"text","text":"answer"}]),
            Ok(json!([{"type":"reasoning","reasoning":"plan"},{"type":"text","text":"answer"}])),
        ),
        (
            json!([{"type":"toolCall","id":"missing","name":"read","arguments":{}}]),
            Err("pi_invalid_final_message"),
        ),
    ] {
        let end = json!({"type":"agent_end","messages":[assistant(content)],"willRetry":false});
        let mut run = projection();
        let mut envelopes = Vec::new();
        for frame in [
            r#"{"type":"agent_start"}"#,
            end.to_string().as_str(),
            r#"{"type":"agent_settled"}"#,
            r#"{"type":"agent_settled"}"#,
        ] {
            envelopes.extend(run.observe(event(frame)).unwrap());
        }
        match expected {
            Ok(content) => {
                assert_run_envelopes(
                    &envelopes,
                    &[EnvelopeType::RUN_STARTED, EnvelopeType::RUN_COMPLETED],
                );
                let completed: RunCompletedPayload = envelopes[1].decode_payload().unwrap();
                assert_eq!(
                    serde_json::to_value(completed.final_response.content).unwrap(),
                    content
                );
            }
            Err(code) => {
                assert_run_envelopes(
                    &envelopes,
                    &[EnvelopeType::RUN_STARTED, EnvelopeType::RUN_FAILED],
                );
                let failure: RunFailedPayload = envelopes[1].decode_payload().unwrap();
                assert_eq!(failure.error.code, code);
            }
        }
    }
}
