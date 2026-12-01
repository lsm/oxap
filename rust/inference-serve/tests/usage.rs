use oxap_inference_serve::{
    failure_code, Envelope, Ids, State, TerminalBlock, Usage, CODE_CREDENTIAL_REJECTED,
    CODE_PROTOCOL_VIOLATION, CODE_PROVIDER_UNAVAILABLE, CODE_RATE_LIMITED, PROFILE, PROTOCOL,
    VERSION,
};
use oxap_provider::{Event, Model, OpenAiStream};
use oxap_validation::ProviderValidator;
use serde_json::{json, Value};
use std::sync::Arc;

const MODEL_REF: &str = "deepseek/openai-completions@deepseek-v4-pro";

fn state() -> State {
    State::new(Arc::new(Ids::default()), "i1", MODEL_REF)
}

fn payload(envelope: &Envelope) -> Value {
    serde_json::from_str(envelope.payload.get()).unwrap()
}

fn wire(usage: &oxap_provider::Usage) -> Value {
    json!(Usage::from(usage))
}

fn streamed_usage(data: &[&str]) -> oxap_provider::Usage {
    let model = Model {
        id: "deepseek-v4-pro".into(),
        api: "openai-completions".into(),
        provider: "deepseek".into(),
        ..Model::default()
    };
    let mut stream = OpenAiStream::new(model, || 0);
    let mut events = Vec::new();
    for chunk in data {
        stream.push(chunk, &mut events);
    }
    stream.finish(&mut events);
    match events.last() {
        Some(Event::Done { message }) => message.usage,
        other => panic!("the stream ended with {other:?}, want done"),
    }
}

fn diagnostics(envelopes: &[Envelope]) -> Vec<String> {
    let create = json!({"protocol": PROTOCOL, "version": VERSION, "profile": PROFILE,
        "type": "inference.create.request", "id": "c1",
        "payload": {"model_ref": MODEL_REF, "messages": [{"role": "user", "content": "hi"}]}});
    let mut lines = vec![create.to_string()];
    lines.extend(envelopes.iter().map(Envelope::to_json));
    let trace = format!("[{}]", lines.join(","));
    ProviderValidator::new()
        .unwrap()
        .validate(trace.as_bytes(), "usage")
        .diagnostics
        .iter()
        .map(|d| format!("{} {}", d.phase.as_str(), d.code))
        .collect()
}

#[test]
fn a_streamed_usage_reports_the_cached_input_apart_and_backfills_the_total() {
    let usage = streamed_usage(&[
        r#"{"choices":[{"index":0,"delta":{"content":"hi"}}]}"#,
        r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":100,"prompt_tokens_details":{"cached_tokens":40},"completion_tokens":5}}"#,
    ]);
    assert_eq!(
        wire(&usage),
        json!({"input_tokens": 60, "cache_read_input_tokens": 40, "output_tokens": 5, "total_tokens": 105})
    );
}

#[test]
fn a_zero_total_is_the_sum_of_every_count_and_a_reported_total_is_kept() {
    let mut usage = oxap_provider::Usage {
        input_tokens: 2,
        cache_write_tokens: 4,
        output_tokens: 1,
        ..Default::default()
    };
    assert_eq!(
        wire(&usage),
        json!({"input_tokens": 2, "cache_write_input_tokens": 4, "output_tokens": 1, "total_tokens": 7})
    );
    usage.total_tokens = 9;
    assert_eq!(wire(&usage)["total_tokens"], 9);
}

#[test]
fn a_terminal_with_usage_carries_it_and_passes_the_provider_validator() {
    let usage = Usage {
        input_tokens: 7,
        output_tokens: 3,
        total_tokens: 10,
        ..Usage::default()
    };
    let text = vec![TerminalBlock::Text("hi".into())];
    let mut completed = state();
    let trace = [
        completed.accepted("c1", "never").unwrap(),
        completed.started(1).unwrap(),
        completed
            .completed_with_usage("stop", &text, Some(&usage))
            .unwrap(),
    ];
    assert_eq!(payload(&trace[2])["usage"], json!(usage));
    assert_eq!(diagnostics(&trace), Vec::<String>::new());

    let mut failed = state();
    let trace = [
        failed.accepted("c1", "never").unwrap(),
        failed
            .failed_with_usage(CODE_PROVIDER_UNAVAILABLE, "down", Some(&usage))
            .unwrap(),
    ];
    assert_eq!(
        payload(&trace[1]),
        json!({"error": {"code": CODE_PROVIDER_UNAVAILABLE, "message": "down"}, "usage": usage})
    );
    assert_eq!(diagnostics(&trace), Vec::<String>::new());
}

#[test]
fn a_terminal_without_usage_has_no_usage_member() {
    let mut held = state();
    let completed = held.completed("stop", &[]).unwrap();
    let failed = held.failed(CODE_PROVIDER_UNAVAILABLE, "down").unwrap();
    assert!(payload(&completed).get("usage").is_none());
    assert!(payload(&failed).get("usage").is_none());
}

#[test]
fn malformed_arguments_settle_a_protocol_violation_that_keeps_the_usage() {
    let usage = Usage {
        input_tokens: 1,
        total_tokens: 1,
        ..Usage::default()
    };
    let call = vec![TerminalBlock::ToolCall {
        tool_call_id: "tc1".into(),
        name: "lookup".into(),
        arguments_json: r#"{"a":"#.into(),
        carry: String::new(),
    }];
    let failed = state()
        .completed_with_usage("tool_use", &call, Some(&usage))
        .unwrap();
    assert_eq!(failed.kind, "inference.failed");
    assert_eq!(payload(&failed)["error"]["code"], CODE_PROTOCOL_VIOLATION);
    assert_eq!(payload(&failed)["usage"], json!(usage));
}

#[test]
fn failure_code_reads_only_an_exact_status() {
    for (message, want) in [
        (
            "anthropic request failed: HTTP 401 (check KEY)",
            CODE_CREDENTIAL_REJECTED,
        ),
        (
            r#"deepseek request failed: HTTP 403{"error":"forbidden"}"#,
            CODE_CREDENTIAL_REJECTED,
        ),
        ("openai request failed: HTTP 500", CODE_PROVIDER_UNAVAILABLE),
        (
            "zai request failed: HTTP 429 (Rate limit reached)",
            CODE_RATE_LIMITED,
        ),
        (
            "openai request failed: HTTP 4010",
            CODE_PROVIDER_UNAVAILABLE,
        ),
        ("connection reset", CODE_PROVIDER_UNAVAILABLE),
        ("request failed: HTTP ", CODE_PROVIDER_UNAVAILABLE),
    ] {
        assert_eq!(failure_code(message), want, "{message}");
    }
}
