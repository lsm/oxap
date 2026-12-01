use oxap_provider::{
    evidence_request_body, inspect_evidence_sse, validate_preset, zai_china_coding_plan,
    zai_preset, EvidenceClass, Preset, Wire,
};
use serde_json::json;
use std::collections::HashSet;

fn preset(wire: Wire) -> Preset {
    Preset {
        id: "fixture".into(),
        wire,
        base_url: "http://127.0.0.1:8080/v1".into(),
        path: "/responses".into(),
        model: "model".into(),
        evidence_class: EvidenceClass::CompatibilityCandidate,
        source_url: String::new(),
        qualification: String::new(),
    }
}

#[test]
fn china_coding_plan_lists_four_complete_presets_and_finds_each_by_id() {
    let mut presets = zai_china_coding_plan();
    assert_eq!(presets.len(), 4);
    let mut seen = HashSet::new();
    for preset in &presets {
        assert!(seen.insert(preset.id.clone()), "duplicate {}", preset.id);
        assert!(!preset.source_url.is_empty() && !preset.qualification.is_empty());
        assert_eq!(validate_preset(preset), Ok(()));
        assert_eq!(zai_preset(&preset.id).as_ref(), Ok(preset));
    }
    presets[0].model = "mutated".into();
    let fresh = zai_preset("zai-cn-responses-control").unwrap();
    assert_eq!(fresh.model, "glm-5.3");
    assert_eq!(fresh.evidence_class.as_str(), "documented-control");
    assert_eq!(fresh.wire.as_str(), "openai-responses");
    let chat = zai_preset("zai-cn-chat").unwrap();
    assert_eq!(chat.wire.as_str(), "openai-chat-completions");
    assert_eq!(
        format!("{}{}", chat.base_url, chat.path),
        "https://open.bigmodel.cn/api/coding/paas/v4/chat/completions"
    );
    assert_eq!(
        zai_preset("missing").unwrap_err(),
        "provider: unknown Z.ai preset \"missing\""
    );
}

#[test]
fn evidence_body_asks_each_wire_for_a_short_streamed_reply() {
    let message = json!([{"role": "user", "content": "Reply with OK."}]);
    assert_eq!(
        evidence_request_body(&preset(Wire::OpenAiResponses)),
        json!({"model": "model", "input": "Reply with OK.", "stream": true})
    );
    assert_eq!(
        evidence_request_body(&preset(Wire::AnthropicMessages)),
        json!({"model": "model", "max_tokens": 8, "messages": message, "stream": true})
    );
    assert_eq!(
        evidence_request_body(&preset(Wire::OpenAiChat)),
        json!({"model": "model", "messages": message, "max_tokens": 8, "stream": true})
    );
}

#[test]
fn validate_preset_refuses_unsafe_bases_and_incomplete_presets() {
    let invalid_base = "provider: preset has an invalid base URL";
    for base in [
        "://invalid",
        "ftp://host",
        "https://",
        "https://user@host/v1",
        "https://host/v1?x=1",
        "https://host/v1#frag",
    ] {
        let mut candidate = preset(Wire::OpenAiResponses);
        candidate.base_url = base.into();
        assert_eq!(
            validate_preset(&candidate),
            Err(invalid_base.into()),
            "{base}"
        );
    }
    let incomplete = "provider: preset is incomplete";
    for change in [
        |p: &mut Preset| p.id.clear(),
        |p: &mut Preset| p.model.clear(),
        |p: &mut Preset| p.path = "responses".into(),
        |p: &mut Preset| p.path = "/responses?x".into(),
    ] {
        let mut candidate = preset(Wire::OpenAiResponses);
        change(&mut candidate);
        assert_eq!(validate_preset(&candidate), Err(incomplete.into()));
    }
}

#[test]
fn inspect_sse_names_events_and_finds_each_wire_completion_marker() {
    let responses = "event: response.created\ndata: {\"type\":\"response.created\"}\n\nevent: response.completed\ndata: {\"type\":\"response.completed\"}\n\n";
    assert_eq!(
        inspect_evidence_sse(Wire::OpenAiResponses, responses),
        Ok((
            vec!["response.created".into(), "response.completed".into()],
            true
        ))
    );
    let messages =
        "data: {\"type\":\"message_start\"}\r\n\r\ndata: {\"type\":\"message_stop\"}\r\n\r\n";
    assert_eq!(
        inspect_evidence_sse(Wire::AnthropicMessages, messages),
        Ok((vec!["message_start".into(), "message_stop".into()], true))
    );
    let chat = "data: {\"choices\":[]}\n\ndata: [DONE]\n\n";
    assert_eq!(
        inspect_evidence_sse(Wire::OpenAiChat, chat),
        Ok((vec![], true))
    );
    assert_eq!(
        inspect_evidence_sse(Wire::OpenAiResponses, chat),
        Ok((vec![], false))
    );
    assert_eq!(
        inspect_evidence_sse(
            Wire::AnthropicMessages,
            "data: {\"type\":\"message_stop\"}\n"
        ),
        Ok((vec!["message_stop".into()], true))
    );
}

#[test]
fn inspect_sse_refuses_data_that_is_not_an_event_object() {
    for data in ["data: {oops\n", "data: [1]\n", "data: {\"type\":7}\n"] {
        assert_eq!(
            inspect_evidence_sse(Wire::OpenAiChat, data),
            Err("provider: malformed SSE JSON".into()),
            "{data}"
        );
    }
    assert_eq!(
        inspect_evidence_sse(Wire::OpenAiChat, "data: null\n"),
        Ok((vec![], false))
    );
}
