#![cfg(unix)]

use futures::{executor::block_on, StreamExt};
use oxap_adapter::{Adapter, Error, OpenRequest, SubmitRequest};
use oxap_adapter_pi::adapter::{Adapter as PiAdapter, Config};
use oxap_protocol::{
    EnvelopeType, Message, MessageContent, MessageRole, Participant, SessionStatus,
};
use tempfile::TempDir;

const PI: &str = r#"set -eu
number=0
while IFS= read -r line; do
    number=$((number + 1))
    printf '%s\n' "$line" >> rpc.log
    case $line in
        *'"type":"get_state"'*)
            printf '{"type":"response","id":"req_%s","command":"get_state","success":true,"data":{"sessionId":"native","thinkingLevel":"off","steeringMode":"all","followUpMode":"all"}}\n' "$number"
            ;;
        *'"type":"prompt"'*)
            printf '%s\n' '{"type":"agent_start"}'
            printf '{"type":"response","id":"req_%s","command":"prompt","success":true}\n' "$number"
            case $MODE in
                complete)
                    printf '%s\n' '{"type":"agent_end","messages":[{"role":"assistant","api":"a","provider":"p","model":"m","timestamp":1,"usage":{},"stopReason":"stop","content":"from Pi"}],"willRetry":false}' '{"type":"agent_settled"}'
                    ;;
                active) ;;
                replay) /bin/cat events.jsonl ;;
                replay-exit) /bin/cat events.jsonl; exit 0 ;;
                *) exit 3 ;;
            esac
            ;;
        *) exit 4 ;;
    esac
done
"#;

fn adapter(root: &TempDir, mode: &str) -> PiAdapter {
    PiAdapter::new(Config {
        executable: "/bin/sh".into(),
        args: vec!["-c".into(), PI.into()],
        working_directory: root.path().to_str().unwrap().into(),
        environment: Some(vec![format!("MODE={mode}")]),
        ..Config::default()
    })
    .unwrap()
}

fn open_request() -> OpenRequest {
    OpenRequest {
        session_id: "session".into(),
        participant: Participant {
            id: "user".into(),
            ..Participant::default()
        },
        ..OpenRequest::default()
    }
}

fn prompt(text: &str) -> SubmitRequest {
    SubmitRequest {
        request: oxap_protocol::MessageSubmitRequest {
            session_id: "session".into(),
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text(text),
                ..Message::default()
            }],
            ..Default::default()
        },
        ..SubmitRequest::default()
    }
}

#[test]
fn submit_waits_for_start_and_streams_one_numbered_terminal() {
    let root = TempDir::new().unwrap();
    let adapter = adapter(&root, "complete");
    let session = block_on(adapter.open(open_request())).unwrap();
    let (first, second) = block_on(async {
        let mut ids = Vec::new();
        for prompt in [prompt("first"), prompt("second")] {
            let (admitted, stream) = session.submit(prompt).await.unwrap();
            assert!(admitted.accepted);
            assert_eq!(admitted.admission.as_str(), "started");
            assert_eq!(admitted.effective_delivery.as_str(), "start");
            assert_eq!(admitted.message_ids.len(), 1);
            let events: Vec<_> = stream.map(Result::unwrap).collect().await;
            assert_eq!(events.len(), 2);
            assert_eq!(events[0].envelope_type, EnvelopeType::RUN_STARTED);
            assert_eq!(events[1].envelope_type, EnvelopeType::RUN_COMPLETED);
            assert_eq!(events[0].sequence, Some(1));
            assert_eq!(events[1].sequence, Some(2));
            assert!(events.iter().all(|event| event.run_id == admitted.run_id));
            let result: oxap_protocol::RunCompletedPayload = events[1].decode_payload().unwrap();
            assert_eq!(
                result.final_response.content.text().as_deref(),
                Some("from Pi")
            );
            ids.push(admitted.run_id.unwrap());
        }
        session.close().await.unwrap();
        (ids.remove(0), ids.remove(0))
    });
    assert_ne!(first, second);
    let native = std::fs::read_to_string(root.path().join("rpc.log")).unwrap();
    assert!(native.contains(r#""message":"first""#));
    assert!(native.contains(r#""message":"second""#));
    println!("native prompts=2 started=2 completed=2 terminal_sequences=2,2");
}

#[test]
fn an_active_run_rejects_a_second_prompt_and_close_settles_the_stream() {
    let root = TempDir::new().unwrap();
    let adapter = adapter(&root, "active");
    let session = block_on(adapter.open(open_request())).unwrap();
    block_on(async {
        assert!(matches!(
            session.submit(prompt("/reset")).await,
            Err(Error::UnsupportedInput)
        ));
        let (admitted, mut stream) = session.submit(prompt("first")).await.unwrap();
        let state = session.state().await.unwrap();
        assert_eq!(state.status, SessionStatus::RUNNING);
        assert_eq!(state.active_run_id, admitted.run_id);
        assert!(matches!(
            session.submit(prompt("second")).await,
            Err(Error::RunActive)
        ));
        session.close().await.unwrap();
        assert_eq!(
            stream.next().await.unwrap().unwrap().envelope_type,
            EnvelopeType::RUN_STARTED
        );
        let failure = stream.next().await.unwrap().unwrap();
        assert_eq!(failure.envelope_type, EnvelopeType::RUN_FAILED);
        assert_eq!(failure.sequence, Some(2));
        assert!(stream.next().await.is_none());
    });
    let native = std::fs::read_to_string(root.path().join("rpc.log")).unwrap();
    assert_eq!(native.matches(r#""type":"prompt""#).count(), 1);
    println!("active run: prompts=1 started=1 failed=1 end_sequence=2");
}

fn replay(frames: &[serde_json::Value]) -> (Vec<oxap_protocol::Envelope>, String) {
    replay_mode(frames, "replay")
}

fn replay_mode(frames: &[serde_json::Value], mode: &str) -> (Vec<oxap_protocol::Envelope>, String) {
    let root = TempDir::new().unwrap();
    let native = frames
        .iter()
        .map(serde_json::Value::to_string)
        .collect::<Vec<_>>();
    std::fs::write(root.path().join("events.jsonl"), native.join("\n") + "\n").unwrap();
    let adapter = adapter(&root, mode);
    let revision = adapter.describe().capability_revision;
    let session = block_on(adapter.open(open_request())).unwrap();
    let events = block_on(async {
        let (_, stream) = session.submit(prompt("from fixture")).await.unwrap();
        let events = stream.map(Result::unwrap).collect().await;
        session.close().await.unwrap();
        events
    });
    (events, revision)
}

#[test]
fn streamed_text_and_reasoning_match_the_pinned_trace() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(&oxap_adapter_pi::adapter::pin().corpus)
        .join("streaming-deltas");
    let frames = std::fs::read_to_string(fixture.join("native.jsonl")).unwrap();
    let frames: Vec<_> = frames
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["raw"].clone())
        .collect();
    let expected: Vec<oxap_protocol::Envelope> =
        serde_json::from_reader(std::fs::File::open(fixture.join("expected-oxap.json")).unwrap())
            .unwrap();
    let (events, revision) = replay(&frames);
    let trace = |events: &[oxap_protocol::Envelope]| {
        events
            .iter()
            .map(|event| {
                let payload: serde_json::Value = event.decode_payload().unwrap();
                (
                    event.envelope_type.clone(),
                    event.sequence,
                    payload["part"].clone(),
                    payload["final_response"]["content"].clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(trace(&events), trace(&expected));
    let completed: oxap_protocol::RunCompletedPayload = events[3].decode_payload().unwrap();
    for event in &events[1..3] {
        assert_eq!(
            event.capability_revision.as_deref(),
            Some(revision.as_str())
        );
        let delta: oxap_protocol::ContentDeltaPayload = event.decode_payload().unwrap();
        assert_eq!(delta.message_id, completed.final_response.id);
    }
    println!("streaming-deltas: sequence=1,2,3,4 reasoning=consider text=answer");
}

#[test]
fn malformed_assistant_updates_fail_once_and_empty_content_uses_deltas() {
    use serde_json::json;

    let update = |assistant| {
        json!({
            "type":"message_update","usage":{},"assistantMessageEvent":assistant
        })
    };
    let end = json!({"type":"agent_end","willRetry":false,"messages":[{
        "role":"assistant","api":"a","provider":"p","model":"m","timestamp":1,
        "usage":{},"stopReason":"stop","content":[]
    }]});
    let settled = json!({"type":"agent_settled"});
    for bad in [
        json!({"type":"text_delta","contentIndex":-1,"delta":"x"}),
        json!({"type":"text_delta","contentIndex":0,"delta":false}),
        json!({"type":"new_delta","contentIndex":0,"delta":"x"}),
        json!({"type":"toolcall_end","contentIndex":0,"toolCall":{"name":false}}),
    ] {
        let (events, _) = replay(&[update(bad), end.clone(), settled.clone()]);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].envelope_type, EnvelopeType::RUN_STARTED);
        assert_eq!(events[1].envelope_type, EnvelopeType::RUN_FAILED);
        let failed: oxap_protocol::RunFailedPayload = events[1].decode_payload().unwrap();
        assert_eq!(failed.error.code, "pi_invalid_message_update");
    }
    let (events, _) = replay(&[
        update(json!({"type":"text_delta","contentIndex":0,"delta":"from deltas"})),
        end,
        settled,
    ]);
    assert_eq!(events.len(), 3);
    assert_eq!(events[1].envelope_type, EnvelopeType::CONTENT_DELTA);
    let completed: oxap_protocol::RunCompletedPayload = events[2].decode_payload().unwrap();
    assert_eq!(
        completed.final_response.content.text().as_deref(),
        Some("from deltas")
    );
    println!("malformed updates=4 failed_once=4; empty final content=from deltas");
}

#[test]
fn interleaved_tool_actions_match_the_pinned_trace() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(&oxap_adapter_pi::adapter::pin().corpus)
        .join("tool-lifecycle");
    let native = std::fs::read_to_string(fixture.join("native.jsonl")).unwrap();
    let frames: Vec<_> = native
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["raw"].clone())
        .collect();
    let expected: Vec<oxap_protocol::Envelope> =
        serde_json::from_reader(std::fs::File::open(fixture.join("expected-oxap.json")).unwrap())
            .unwrap();
    let (actual, revision) = replay(&frames);
    let shape = |events: &[oxap_protocol::Envelope]| {
        let mut calls = Vec::new();
        events
            .iter()
            .map(|event| {
                let mut payload: serde_json::Value = event.decode_payload().unwrap();
                let payload = payload.as_object_mut().unwrap();
                for field in ["session_id", "run_id", "started_at_ms"] {
                    payload.remove(field);
                }
                if let Some(tool) = payload.remove("tool_call_id") {
                    assert_eq!(
                        tool.as_str(),
                        event.tool_call_id.as_ref().map(|id| id.as_str())
                    );
                    if event.envelope_type == EnvelopeType::ACTION_CALL_REQUESTED {
                        calls.push(tool.clone());
                    }
                    payload.insert(
                        "tool_slot".into(),
                        calls.iter().position(|id| *id == tool).unwrap().into(),
                    );
                }
                if let Some(final_response) = payload.get_mut("final_response") {
                    final_response.as_object_mut().unwrap().remove("id");
                }
                let reply = event.in_reply_to.as_ref().map(|id| {
                    events
                        .iter()
                        .find(|event| &event.id == id)
                        .unwrap()
                        .sequence
                        .unwrap()
                });
                (
                    event.envelope_type.clone(),
                    event.sequence,
                    reply,
                    payload.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(shape(&actual), shape(&expected));
    assert!(actual[1..8]
        .iter()
        .all(|event| event.capability_revision.as_deref() == Some(revision.as_str())));
    println!("tool-lifecycle: sequence=1..9 requested=2 started=2 progress=1 tool_completed=1 tool_failed=1 run_completed=1");
}

#[test]
fn final_tool_content_reuses_the_public_id_and_open_tools_settle_first() {
    use serde_json::json;

    let start = json!({"type":"tool_execution_start","toolCallId":"foreign","toolName":"read","args":{"path":"a"}});
    let end = json!({"type":"agent_end","willRetry":false,"messages":[{
        "role":"assistant","api":"a","provider":"p","model":"m","timestamp":1,
        "usage":{},"stopReason":"stop",
        "content":[{"type":"toolCall","id":"foreign","name":"read","arguments":{"path":"a"}}]
    }]});
    let (events, _) = replay(&[start, end, json!({"type":"agent_settled"})]);
    let expected = [
        EnvelopeType::RUN_STARTED,
        EnvelopeType::ACTION_CALL_REQUESTED,
        EnvelopeType::ACTION_CALL_STARTED,
        EnvelopeType::ACTION_CALL_FAILED,
        EnvelopeType::RUN_COMPLETED,
    ];
    assert_eq!(
        events
            .iter()
            .map(|event| event.envelope_type.clone())
            .collect::<Vec<_>>(),
        expected
    );
    let id = events[1].tool_call_id.as_ref().unwrap();
    assert_ne!(id.as_str(), "foreign");
    assert_eq!(events[3].tool_call_id.as_ref(), Some(id));
    assert_eq!(events[3].in_reply_to.as_ref(), Some(&events[2].id));
    let failed: oxap_protocol::ActionCallPayload = events[3].decode_payload().unwrap();
    assert_eq!(failed.error.unwrap().code, "pi_incomplete_tool");
    let completed: oxap_protocol::RunCompletedPayload = events[4].decode_payload().unwrap();
    let parts = completed.final_response.content.parts().unwrap();
    assert_eq!(parts[0].tool_call_id.as_ref(), Some(id));
    assert_eq!(
        parts[0].arguments_json.as_ref().unwrap().get(),
        r#"{"path":"a"}"#
    );
    println!("open tool: failed before run.completed, final tool_call_id matches the action");
}

#[test]
fn process_exit_cancels_the_open_tool_before_inferred_failure() {
    let (events, _) = replay_mode(
        &[serde_json::json!({
            "type":"tool_execution_start","toolCallId":"foreign","toolName":"read","args":{}
        })],
        "replay-exit",
    );
    assert_eq!(
        events
            .iter()
            .map(|event| event.envelope_type.clone())
            .collect::<Vec<_>>(),
        [
            EnvelopeType::RUN_STARTED,
            EnvelopeType::ACTION_CALL_REQUESTED,
            EnvelopeType::ACTION_CALL_STARTED,
            EnvelopeType::ACTION_CALL_CANCELLED,
            EnvelopeType::RUN_FAILED,
        ]
    );
    assert_eq!(events[3].tool_call_id, events[2].tool_call_id);
    assert_eq!(events[3].in_reply_to.as_ref(), Some(&events[2].id));
    let failed: oxap_protocol::RunFailedPayload = events[4].decode_payload().unwrap();
    assert_eq!(failed.error.code, "pi_process_exit");
    assert_eq!(failed.settled_by, "inferred");
    println!("tool process exit: cancelled before inferred run failure");
}

#[test]
fn malformed_final_message_and_unknown_tool_reference_settle_open_tools_differently() {
    use serde_json::json;

    let start = json!({"type":"tool_execution_start","toolCallId":"t","toolName":"read","args":{}});
    for (content, tool_terminal) in [
        (
            json!([{"type":"text","text":false}]),
            EnvelopeType::ACTION_CALL_CANCELLED,
        ),
        (
            json!([{"type":"toolCall","id":"unknown","name":"read","arguments":{}}]),
            EnvelopeType::ACTION_CALL_FAILED,
        ),
    ] {
        let final_message = json!({"role":"assistant","api":"a","provider":"p","model":"m",
            "timestamp":1,"usage":{},"stopReason":"stop","content":content});
        let (events, _) = replay(&[
            start.clone(),
            json!({"type":"agent_end","willRetry":false,"messages":[final_message]}),
            json!({"type":"agent_settled"}),
        ]);
        assert_eq!(events.len(), 5);
        assert_eq!(events[3].envelope_type, tool_terminal);
        assert_eq!(events[3].in_reply_to.as_ref(), Some(&events[2].id));
        assert_eq!(events[4].envelope_type, EnvelopeType::RUN_FAILED);
        let failed: oxap_protocol::RunFailedPayload = events[4].decode_payload().unwrap();
        assert_eq!(failed.error.code, "pi_invalid_final_message");
    }
    println!(
        "invalid final message: malformed block cancels open tool; unresolved reference fails it"
    );
}
