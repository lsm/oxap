use oxap_inference_serve::{
    parts_of, Envelope, Ids, Refused, State, TerminalBlock, CODE_PROTOCOL_VIOLATION,
    CODE_PROVIDER_UNAVAILABLE, PROFILE, PROTOCOL, VERSION,
};
use oxap_provider::{AssistantBlock, TextPart, ThinkingPart, ToolCall};
use oxap_validation::ProviderValidator;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

const SCOPED: [&str; 6] = [
    "inference.started",
    "inference.part.started",
    "inference.part.delta",
    "inference.part.ended",
    "inference.completed",
    "inference.failed",
];

fn state(inference_id: &str) -> State {
    State::new(Arc::new(Ids::default()), inference_id, "m")
}

fn keys(value: &Value) -> Vec<String> {
    let mut out: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
    out.sort();
    out
}

fn validate(envelopes: &[Envelope]) -> Vec<String> {
    let trace = Value::Array(envelopes.iter().map(Envelope::to_value).collect());
    ProviderValidator::new()
        .unwrap()
        .validate(trace.to_string().as_bytes(), "built-by-this-layer")
        .diagnostics
        .iter()
        .map(|diagnostic| format!("{} {}", diagnostic.phase.as_str(), diagnostic.code))
        .collect()
}

fn malformed_call() -> Vec<TerminalBlock> {
    vec![TerminalBlock::ToolCall {
        tool_call_id: "tc1".into(),
        name: "lookup".into(),
        arguments_json: r#"{"city":"#.into(),
        carry: String::new(),
    }]
}

#[test]
fn the_sequence_opens_at_one_and_counts_every_scoped_envelope() {
    let mut held = state("i1");
    assert_eq!(held.started(1).unwrap().sequence, Some(1));
    for (offset, kind) in SCOPED[1..5].iter().enumerate() {
        let envelope = held.emit(kind, None, json!({})).unwrap();
        assert_eq!(envelope.sequence, Some(offset as u64 + 2), "{kind}");
    }
}

#[test]
fn only_the_six_scoped_types_carry_a_sequence_and_an_inference_id() {
    let mut held = state("i1");
    for kind in ["inference.create.request", "inference.create.response"] {
        let envelope = held.emit(kind, None, json!({})).unwrap().to_value();
        assert!(envelope.get("sequence").is_none(), "{kind}");
        assert!(envelope.get("inference_id").is_none(), "{kind}");
    }
    for kind in SCOPED {
        let envelope = held.emit(kind, None, json!({})).unwrap();
        assert!(envelope.sequence.is_some(), "{kind}");
        assert_eq!(envelope.inference_id.as_deref(), Some("i1"), "{kind}");
    }
}

#[test]
fn an_accepted_create_names_its_inference_but_consumes_no_sequence() {
    let mut held = state("i1");
    let accepted = held.accepted("c0", "on_part_end").unwrap().to_value();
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
    let refused = held
        .refused("c0", "model_not_found", "no such model")
        .unwrap()
        .to_value();
    assert!(refused.get("inference_id").is_none());
    assert_eq!(
        refused["payload"],
        json!({"accepted": false, "error": {"code": "model_not_found", "message": "no such model"}})
    );
    assert_eq!(held.started(1), Err(Refused));
}

#[test]
fn every_envelope_carries_the_profile_header_and_an_id() {
    let mut held = state("i1");
    let envelope = held.started(1).unwrap().to_value();
    assert_eq!(envelope["protocol"], PROTOCOL);
    assert_eq!(envelope["version"], VERSION);
    assert_eq!(envelope["profile"], PROFILE);
    assert_eq!(envelope["id"], "e1");
}

#[test]
fn a_failure_nests_its_code_and_message_under_error() {
    let failed = state("i1")
        .failed(CODE_PROVIDER_UNAVAILABLE, "the provider stream failed")
        .unwrap();
    assert_eq!(
        failed.payload,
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
        completed.payload,
        json!({"stop_reason": "tool_use", "message": {"role": "assistant", "content": [
            {"type": "reasoning", "reasoning": "think", "carry": "sig-1"},
            {"type": "text", "text": "hello"},
            {"type": "tool_call", "tool_call_id": "tc1", "name": "lookup", "arguments_json": {}, "carry": "sig-2"},
        ]}})
    );
}

#[test]
fn empty_reasoning_keeps_its_member_and_an_empty_terminal_is_the_empty_string() {
    let terminal = parts_of(&[AssistantBlock::Thinking(ThinkingPart::default())]);
    let completed = state("i1").completed("stop", &terminal).unwrap();
    let block = &completed.payload["message"]["content"][0];
    assert_eq!(keys(block), ["reasoning", "type"]);
    let empty = state("i1").completed("stop", &[]).unwrap();
    assert_eq!(empty.payload["message"]["content"], "");
}

#[test]
fn malformed_tool_call_arguments_settle_the_inference_as_a_protocol_violation() {
    let mut held = state("i1");
    let started = held.started(1_700_000_000_000).unwrap();
    let failed = held.completed("tool_use", &malformed_call()).unwrap();
    assert_eq!(failed.kind, "inference.failed");
    assert_eq!(failed.payload["error"]["code"], CODE_PROTOCOL_VIOLATION);
    assert!(failed.payload["error"]["message"]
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
    let mut trace = vec![
        held.accepted("c0", "never").unwrap(),
        held.started(1_700_000_000_000).unwrap(),
    ];
    let part = |kind: &str| json!({"part_index": 0, "part_kind": kind});
    trace.push(
        held.emit("inference.part.started", None, part("text"))
            .unwrap(),
    );
    trace.push(
        held.emit(
            "inference.part.delta",
            None,
            json!({"part_index": 0, "delta": "hi"}),
        )
        .unwrap(),
    );
    let mut ended = part("text");
    ended["text"] = json!("hi");
    trace.push(held.emit("inference.part.ended", None, ended).unwrap());
    let terminal = parts_of(&[AssistantBlock::Text(TextPart { text: "hi".into() })]);
    trace.push(held.completed("stop", &terminal).unwrap());
    assert_eq!(validate(&trace), Vec::<String>::new());
}

#[test]
fn the_validator_rejects_a_flat_failure_payload() {
    let mut held = state("i1");
    let flat = held
        .emit(
            "inference.failed",
            None,
            json!({"code": "provider_unavailable", "message": "flat"}),
        )
        .unwrap();
    assert_eq!(validate(&[flat]), ["schema schema_invalid"]);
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
                    let envelope = held.emit("inference.part.delta", None, json!({})).unwrap();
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
