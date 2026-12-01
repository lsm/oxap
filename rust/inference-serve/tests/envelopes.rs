use oxap_inference_serve::{
    parts_of, Envelope, Ids, Part, Refused, State, TerminalBlock, CODE_PROTOCOL_VIOLATION,
    CODE_PROVIDER_UNAVAILABLE, PROFILE, PROTOCOL, VERSION,
};
use oxap_provider::{AssistantBlock, TextPart, ThinkingPart, ToolCall};
use oxap_validation::ProviderValidator;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

fn state(inference_id: &str) -> State {
    State::new(Arc::new(Ids::default()), inference_id, "m")
}

fn whole(envelope: &Envelope) -> Value {
    serde_json::from_str(&envelope.to_json()).unwrap()
}

fn payload(envelope: &Envelope) -> Value {
    whole(envelope)["payload"].clone()
}

fn keys(value: &Value) -> Vec<String> {
    let mut out: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
    out.sort();
    out
}

fn validate(envelopes: &[Envelope]) -> Vec<String> {
    let lines: Vec<String> = envelopes.iter().map(Envelope::to_json).collect();
    let trace = format!("[{}]", lines.join(","));
    ProviderValidator::new()
        .unwrap()
        .validate(trace.as_bytes(), "built-by-this-layer")
        .diagnostics
        .iter()
        .map(|diagnostic| format!("{} {}", diagnostic.phase.as_str(), diagnostic.code))
        .collect()
}

fn call(arguments_json: &str) -> Vec<TerminalBlock> {
    vec![TerminalBlock::ToolCall {
        tool_call_id: "tc1".into(),
        name: "lookup".into(),
        arguments_json: arguments_json.into(),
        carry: String::new(),
    }]
}

#[test]
fn every_scoped_envelope_carries_the_inference_and_the_next_sequence_from_one() {
    let mut held = state("i1");
    let emitted = [
        held.started(1).unwrap(),
        held.part(Part::Started, &json!({})).unwrap(),
        held.part(Part::Delta, &json!({})).unwrap(),
        held.part(Part::Ended, &json!({})).unwrap(),
        held.completed("stop", &[]).unwrap(),
        held.failed(CODE_PROVIDER_UNAVAILABLE, "x").unwrap(),
    ];
    let kinds: Vec<&str> = emitted.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "inference.started",
            "inference.part.started",
            "inference.part.delta",
            "inference.part.ended",
            "inference.completed",
            "inference.failed",
        ]
    );
    for (offset, envelope) in emitted.iter().enumerate() {
        assert_eq!(
            envelope.sequence,
            Some(offset as u64 + 1),
            "{}",
            envelope.kind
        );
        assert_eq!(envelope.inference_id.as_deref(), Some("i1"));
    }
}

#[test]
fn an_accepted_create_names_its_inference_but_consumes_no_sequence() {
    let mut held = state("i1");
    let accepted = whole(&held.accepted("c0", "on_part_end").unwrap());
    assert_eq!(accepted["in_reply_to"], "c0");
    assert_eq!(accepted["inference_id"], "i1");
    assert!(accepted.get("sequence").is_none());
    assert_eq!(
        accepted["payload"],
        json!({"accepted": true, "honoured": {"include_snapshot": "on_part_end"}})
    );
    assert_eq!(held.started(1).unwrap().sequence, Some(1));
}

#[test]
fn a_refused_create_names_no_inference_and_nothing_scoped_follows_it() {
    let mut held = state("i-already-allocated");
    let refused = whole(
        &held
            .refused("c0", "model_not_found", "no such model")
            .unwrap(),
    );
    assert!(refused.get("inference_id").is_none());
    assert!(refused.get("sequence").is_none());
    assert_eq!(
        refused["payload"],
        json!({"accepted": false, "error": {"code": "model_not_found", "message": "no such model"}})
    );
    assert!(matches!(held.started(1), Err(Refused)));
    assert!(matches!(held.part(Part::Delta, &json!({})), Err(Refused)));
}

#[test]
fn every_envelope_carries_the_profile_header_and_an_id() {
    let envelope = whole(&state("i1").started(1).unwrap());
    assert_eq!(envelope["protocol"], PROTOCOL);
    assert_eq!(envelope["version"], VERSION);
    assert_eq!(envelope["profile"], PROFILE);
    assert_eq!(envelope["type"], "inference.started");
    assert_eq!(envelope["id"], "e1");
}

#[test]
fn a_failure_nests_its_code_and_message_under_error() {
    let failed = state("i1")
        .failed(CODE_PROVIDER_UNAVAILABLE, "the provider stream failed")
        .unwrap();
    assert_eq!(
        payload(&failed),
        json!({"error": {"code": "provider_unavailable", "message": "the provider stream failed"}})
    );
}

#[test]
fn the_terminal_assembles_the_parts_in_order_with_their_carries() {
    let terminal = parts_of(&[
        AssistantBlock::Thinking(ThinkingPart {
            thinking: "think".into(),
            signature: "sig-1".into(),
        }),
        AssistantBlock::Text(TextPart {
            text: "hello".into(),
        }),
        AssistantBlock::ToolCall(ToolCall {
            id: "tc1".into(),
            name: "lookup".into(),
            arguments: String::new(),
            thought_signature: Some("sig-2".into()),
        }),
    ]);
    let completed = state("i1").completed("tool_use", &terminal).unwrap();
    assert_eq!(
        payload(&completed),
        json!({"stop_reason": "tool_use", "message": {"role": "assistant", "content": [
            {"type": "reasoning", "reasoning": "think", "carry": "sig-1"},
            {"type": "text", "text": "hello"},
            {"type": "tool_call", "tool_call_id": "tc1", "name": "lookup", "arguments_json": {}, "carry": "sig-2"},
        ]}})
    );
}

#[test]
fn tool_call_arguments_reach_the_wire_as_the_provider_wrote_them() {
    let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    for arguments in [r#"{"z":1,"a":18446744073709551616123}"#, deep.as_str()] {
        let completed = state("i1").completed("tool_use", &call(arguments)).unwrap();
        assert_eq!(completed.kind, "inference.completed");
        let text = completed.to_json();
        assert!(
            text.contains(&format!(r#""arguments_json":{arguments}"#)),
            "{text}"
        );
    }
}

#[test]
fn empty_reasoning_keeps_its_member_and_an_empty_terminal_is_the_empty_string() {
    let terminal = parts_of(&[AssistantBlock::Thinking(ThinkingPart::default())]);
    let completed = state("i1").completed("stop", &terminal).unwrap();
    assert_eq!(
        keys(&payload(&completed)["message"]["content"][0]),
        ["reasoning", "type"]
    );
    let empty = state("i1").completed("stop", &[]).unwrap();
    assert_eq!(payload(&empty)["message"]["content"], "");
}

#[test]
fn malformed_tool_call_arguments_settle_the_inference_as_a_protocol_violation() {
    let mut held = state("i1");
    let started = held.started(1_700_000_000_000).unwrap();
    let failed = held.completed("tool_use", &call(r#"{"city":"#)).unwrap();
    assert_eq!(failed.kind, "inference.failed");
    let error = &payload(&failed)["error"];
    assert_eq!(error["code"], CODE_PROTOCOL_VIOLATION);
    assert!(error["message"]
        .as_str()
        .unwrap()
        .contains("arguments_json"));
    assert_eq!(validate(&[started, failed]), Vec::<String>::new());
}

#[test]
fn a_trace_this_layer_builds_passes_the_provider_validator() {
    let mut held = State::new(
        Arc::new(Ids::default()),
        "i1",
        "openai/openai-completions@gpt-4o",
    );
    let trace = vec![
        held.accepted("c0", "never").unwrap(),
        held.started(1_700_000_000_000).unwrap(),
        held.part(
            Part::Started,
            &json!({"part_index": 0, "part_kind": "text"}),
        )
        .unwrap(),
        held.part(Part::Delta, &json!({"part_index": 0, "delta": "hi"}))
            .unwrap(),
        held.part(
            Part::Ended,
            &json!({"part_index": 0, "part_kind": "text", "text": "hi"}),
        )
        .unwrap(),
        held.completed(
            "stop",
            &parts_of(&[AssistantBlock::Text(TextPart { text: "hi".into() })]),
        )
        .unwrap(),
    ];
    assert_eq!(validate(&trace), Vec::<String>::new());
}

#[test]
fn inferences_sharing_a_connection_never_repeat_an_id_and_keep_their_own_sequence() {
    let ids = Arc::new(Ids::default());
    let seen = Arc::new(Mutex::new(HashSet::new()));
    let workers: Vec<_> = ["i-a", "i-b", "i-c"]
        .into_iter()
        .map(|inference| {
            let mut held = State::new(ids.clone(), inference, "m");
            let seen = seen.clone();
            std::thread::spawn(move || {
                assert_eq!(held.started(1).unwrap().sequence, Some(1));
                for _ in 0..200 {
                    let envelope = held.part(Part::Delta, &json!({})).unwrap();
                    assert!(seen.lock().unwrap().insert(envelope.id));
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    assert_eq!(seen.lock().unwrap().len(), 600);
}
