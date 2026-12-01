use oxap_inference_serve::{
    Envelope, Ids, PumpError, State, CODE_ABORTED, CODE_CREDENTIAL_REJECTED, CODE_ENDPOINT_ERROR,
    CODE_PROTOCOL_VIOLATION, CODE_PROVIDER_UNAVAILABLE, PROFILE, PROTOCOL, REASON_CANCELLED,
    VERSION,
};
use oxap_provider::{
    AssistantBlock, AssistantMessage, Event, Model, OpenAiStream, StopReason, TextPart,
    ThinkingPart, ToolCall, Usage,
};
use oxap_validation::ProviderValidator;
use serde_json::{json, Value};
use std::sync::Arc;

const MODEL_REF: &str = "deepseek/openai-completions@deepseek-v4-pro";

fn state() -> State {
    State::new(Arc::new(Ids::default()), "i1", MODEL_REF)
}

fn message(stop_reason: StopReason, content: Vec<AssistantBlock>) -> AssistantMessage {
    AssistantMessage {
        content,
        api: String::new(),
        provider: String::new(),
        model: String::new(),
        usage: Usage::default(),
        stop_reason,
        timestamp: 0,
    }
}

fn partial() -> AssistantMessage {
    message(StopReason::Stop, Vec::new())
}

fn tool_start(index: usize, id: &str, name: &str) -> Event {
    Event::ToolCallStart {
        content_index: index,
        id: id.into(),
        name: name.into(),
        partial: partial(),
    }
}

fn tool_end(index: usize, arguments: &str) -> Event {
    Event::ToolCallEnd {
        content_index: index,
        tool_call: ToolCall {
            id: "c".into(),
            name: "n".into(),
            arguments: arguments.into(),
            thought_signature: None,
        },
        partial: partial(),
    }
}

fn text_start(index: usize) -> Event {
    Event::TextStart {
        content_index: index,
        partial: partial(),
    }
}

fn streamed(provider: &str, data: &[&str]) -> Vec<Event> {
    let model = Model {
        id: "deepseek-v4-pro".into(),
        api: "openai-completions".into(),
        provider: provider.into(),
        ..Model::default()
    };
    let mut stream = OpenAiStream::new(model, || 0);
    let mut events = vec![stream.start()];
    for chunk in data {
        stream.push(chunk, &mut events);
    }
    stream.finish(&mut events);
    events
}

fn pump_all(events: &[Event]) -> Vec<Envelope> {
    let mut held = state();
    let mut out = vec![held.accepted("c1", "never").unwrap()];
    for event in events {
        out.extend(held.pump(event, 1_700_000_000_000).unwrap());
    }
    out
}

fn payload(envelope: &Envelope) -> Value {
    serde_json::from_str(envelope.payload.get()).unwrap()
}

fn kinds(envelopes: &[Envelope]) -> Vec<&str> {
    envelopes.iter().map(|e| e.kind.as_str()).collect()
}

fn assert_valid(envelopes: &[Envelope]) {
    let create = json!({"protocol": PROTOCOL, "version": VERSION, "profile": PROFILE,
        "type": "inference.create.request", "id": "c1",
        "payload": {"model_ref": MODEL_REF, "messages": [{"role": "user", "content": "hi"}]}});
    let mut lines = vec![create.to_string()];
    lines.extend(envelopes.iter().map(Envelope::to_json));
    let trace = format!("[{}]", lines.join(","));
    let result = ProviderValidator::new()
        .unwrap()
        .validate(trace.as_bytes(), "pumped");
    let diagnostics: Vec<String> = result
        .diagnostics
        .iter()
        .map(|d| format!("{} {}", d.phase.as_str(), d.code))
        .collect();
    assert!(diagnostics.is_empty(), "{diagnostics:?} in {trace}");
}

fn error_code(envelope: &Envelope) -> Value {
    assert_eq!(envelope.kind, "inference.failed");
    payload(envelope)["error"]["code"].clone()
}

#[test]
fn a_streamed_reasoning_then_text_turn_pumps_two_parts_a_valid_trace_and_cached_usage() {
    let envelopes = pump_all(&streamed(
        "deepseek",
        &[
            r#"{"choices":[{"index":0,"delta":{"reasoning_content":"think"}}]}"#,
            r#"{"choices":[{"index":0,"delta":{"content":"answer"}}]}"#,
            r#"{"choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":100,"prompt_tokens_details":{"cached_tokens":40},"completion_tokens":5}}"#,
        ],
    ));
    let ended: Vec<String> = envelopes
        .iter()
        .filter(|e| e.kind == "inference.part.ended")
        .map(|e| {
            let held = payload(e);
            format!(
                "{}:{}",
                held["part_kind"].as_str().unwrap(),
                held["text"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(ended, ["reasoning:think", "text:answer"]);
    let completed = payload(envelopes.last().unwrap());
    assert_eq!(completed["stop_reason"], "stop");
    assert_eq!(
        completed["usage"],
        json!({"input_tokens": 60, "cache_read_input_tokens": 40, "output_tokens": 5, "total_tokens": 105})
    );
    assert_valid(&envelopes);
}

#[test]
fn a_kimi_reasoning_turn_and_an_empty_reply_both_complete_with_a_valid_trace() {
    for (provider, data) in [
        (
            "kimi",
            vec![
                r#"{"choices":[{"index":0,"delta":{"reasoning_content":"plan"}}]}"#,
                r#"{"choices":[{"index":0,"delta":{"content":"answer"}}]}"#,
            ],
        ),
        ("deepseek", vec![]),
    ] {
        let envelopes = pump_all(&streamed(provider, &data));
        assert_eq!(
            envelopes.last().unwrap().kind,
            "inference.completed",
            "{provider}"
        );
        assert_valid(&envelopes);
    }
}

#[test]
fn a_text_then_tool_call_turn_pumps_a_valid_trace_with_raw_arguments_and_carry() {
    let call = ToolCall {
        id: "call_1".into(),
        name: "read".into(),
        arguments: r#"{"path":"a","b":1}"#.into(),
        thought_signature: Some("sig".into()),
    };
    let mut done = message(
        StopReason::ToolUse,
        vec![
            AssistantBlock::Text(TextPart {
                text: "look".into(),
            }),
            AssistantBlock::ToolCall(call.clone()),
        ],
    );
    done.usage = Usage {
        input_tokens: 7,
        output_tokens: 3,
        total_tokens: 10,
        ..Usage::default()
    };
    let envelopes = pump_all(&[
        Event::Start { partial: partial() },
        text_start(0),
        Event::TextDelta {
            content_index: 0,
            delta: "look".into(),
            partial: partial(),
        },
        Event::TextEnd {
            content_index: 0,
            text: "look".into(),
            partial: partial(),
        },
        tool_start(1, "call_1", "read"),
        Event::ToolCallDelta {
            content_index: 1,
            delta: "{".into(),
            partial: partial(),
        },
        Event::ToolCallEnd {
            content_index: 1,
            tool_call: call,
            partial: partial(),
        },
        Event::Keepalive,
        Event::Done { message: done },
    ]);
    assert_eq!(
        kinds(&envelopes),
        [
            "inference.create.response",
            "inference.started",
            "inference.part.started",
            "inference.part.delta",
            "inference.part.ended",
            "inference.part.started",
            "inference.part.delta",
            "inference.part.ended",
            "inference.completed",
        ]
    );
    let sequences: Vec<u64> = envelopes.iter().filter_map(|e| e.sequence).collect();
    assert_eq!(sequences, (1..=8).collect::<Vec<u64>>());
    assert!(envelopes[7]
        .payload
        .get()
        .contains(r#""arguments_json":{"path":"a","b":1}"#));
    assert_eq!(payload(&envelopes[7])["carry"], "sig");
    let completed = payload(&envelopes[8]);
    assert_eq!(completed["stop_reason"], "tool_use");
    assert_eq!(
        completed["usage"],
        json!({"input_tokens": 7, "output_tokens": 3, "total_tokens": 10})
    );
    assert_valid(&envelopes);
}

#[test]
fn a_reasoning_part_ends_with_the_signature_of_its_partial_block_as_carry() {
    let mut held = state();
    held.pump(
        &Event::ThinkingStart {
            content_index: 0,
            partial: partial(),
        },
        1,
    )
    .unwrap();
    let signed = message(
        StopReason::Stop,
        vec![AssistantBlock::Thinking(ThinkingPart {
            thinking: "ponder".into(),
            signature: "sig-9".into(),
        })],
    );
    let out = held
        .pump(
            &Event::ThinkingEnd {
                content_index: 0,
                thinking: "ponder".into(),
                partial: signed,
            },
            1,
        )
        .unwrap();
    assert_eq!(
        payload(&out[0]),
        json!({"part_index": 0, "part_kind": "reasoning", "text": "ponder", "carry": "sig-9"})
    );
}

#[test]
fn a_provider_error_settles_the_code_its_reason_names() {
    for (reason, code, text) in [
        (
            "deepseek request failed: HTTP 401 (check KEY)",
            CODE_CREDENTIAL_REJECTED,
            "deepseek request failed: HTTP 401 (check KEY)",
        ),
        (
            REASON_CANCELLED,
            CODE_ABORTED,
            "the caller cancelled this inference",
        ),
        ("", CODE_PROVIDER_UNAVAILABLE, "the provider stream failed"),
    ] {
        let mut held = state();
        held.pump(&text_start(0), 1).unwrap();
        let out = held
            .pump(
                &Event::Error {
                    reason: reason.into(),
                },
                1,
            )
            .unwrap();
        assert_eq!(error_code(&out[0]), code);
        assert_eq!(payload(&out[0])["error"]["message"], text);
    }
}

#[test]
fn a_done_that_cannot_be_assembled_settles_a_failure() {
    let mut open = state();
    open.pump(&tool_start(0, "c", "n"), 1).unwrap();
    let out = open
        .pump(
            &Event::Done {
                message: message(StopReason::ToolUse, vec![]),
            },
            1,
        )
        .unwrap();
    assert_eq!(error_code(&out[0]), CODE_ENDPOINT_ERROR);
    assert!(payload(&out[0]).get("usage").is_none());

    let mut unended = state();
    let reply = vec![AssistantBlock::Text(TextPart {
        text: "answer".into(),
    })];
    let out = unended
        .pump(
            &Event::Done {
                message: message(StopReason::Stop, reply),
            },
            1,
        )
        .unwrap();
    assert_eq!(error_code(&out[0]), CODE_ENDPOINT_ERROR);

    let mut failed = state();
    let mut reported = message(StopReason::Error, vec![]);
    reported.usage = Usage {
        input_tokens: 2,
        output_tokens: 1,
        ..Usage::default()
    };
    let out = failed.pump(&Event::Done { message: reported }, 1).unwrap();
    assert_eq!(error_code(&out[0]), CODE_PROVIDER_UNAVAILABLE);
    assert_eq!(payload(&out[0])["usage"]["total_tokens"], 3);
}

#[test]
fn nothing_but_a_keepalive_follows_a_terminal() {
    let mut held = state();
    assert!(held.pump(&Event::Keepalive, 1).unwrap().is_empty());
    assert_eq!(
        held.pump(&Event::Start { partial: partial() }, 1).unwrap()[0].sequence,
        Some(1)
    );
    held.pump(
        &Event::Error {
            reason: "boom".into(),
        },
        1,
    )
    .unwrap();
    for event in [
        Event::Done {
            message: message(StopReason::Stop, vec![]),
        },
        Event::Error {
            reason: "again".into(),
        },
        text_start(0),
    ] {
        assert_eq!(
            held.pump(&event, 1).unwrap_err(),
            PumpError::TerminalEmitted
        );
    }
    assert!(held.pump(&Event::Keepalive, 1).unwrap().is_empty());
}

#[test]
fn the_part_gates_refuse_without_consuming_a_sequence() {
    let text_end = |index| Event::TextEnd {
        content_index: index,
        text: String::new(),
        partial: partial(),
    };
    let cases = [
        (
            vec![text_start(0)],
            text_start(1),
            PumpError::PartAlreadyOpen,
        ),
        (
            vec![],
            tool_start(0, "c", ""),
            PumpError::ToolCallIdentityNeeded,
        ),
        (
            vec![],
            Event::ThinkingDelta {
                content_index: 0,
                delta: "x".into(),
                partial: partial(),
            },
            PumpError::NoOpenPart,
        ),
        (
            vec![text_start(0)],
            Event::TextDelta {
                content_index: 1,
                delta: "x".into(),
                partial: partial(),
            },
            PumpError::PartIndexMismatch,
        ),
        (
            vec![text_start(0)],
            text_end(1),
            PumpError::PartIndexMismatch,
        ),
        (
            vec![tool_start(0, "c", "n")],
            text_end(0),
            PumpError::ToolCallNeedsCall,
        ),
        (
            vec![text_start(0)],
            tool_end(0, "{}"),
            PumpError::PartKindMismatch,
        ),
        (
            vec![text_start(0)],
            Event::ThinkingEnd {
                content_index: 0,
                thinking: String::new(),
                partial: partial(),
            },
            PumpError::PartKindMismatch,
        ),
    ];
    for (setup, event, want) in cases {
        let mut held = state();
        for step in &setup {
            held.pump(step, 1).unwrap();
        }
        assert_eq!(held.pump(&event, 1).unwrap_err(), want, "{event:?}");
        let next = held.pump(&Event::Error { reason: "x".into() }, 1).unwrap();
        assert_eq!(next[0].sequence, Some(setup.len() as u64 + 1), "{event:?}");
    }
}

#[test]
fn a_tool_call_end_settles_malformed_arguments_and_fills_absent_ones() {
    let mut malformed = state();
    malformed.pump(&tool_start(0, "c", "n"), 1).unwrap();
    let out = malformed.pump(&tool_end(0, r#"{"a":"#), 1).unwrap();
    assert_eq!(error_code(&out[0]), CODE_PROTOCOL_VIOLATION);

    let mut absent = state();
    absent.pump(&tool_start(0, "c", "n"), 1).unwrap();
    let out = absent.pump(&tool_end(0, ""), 1).unwrap();
    assert_eq!(payload(&out[0])["tool_call"]["arguments_json"], json!({}));
}
