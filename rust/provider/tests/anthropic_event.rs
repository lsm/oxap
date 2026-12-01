use oxap_provider::{
    anthropic_empty_response_reason, parse_anthropic_event, AnthropicBlockType, AnthropicDelta,
    AnthropicEvent, StopReason, Usage, API_ERROR_REASON, EMPTY_RESPONSE_REASON,
};

fn parse(data: &str) -> Option<AnthropicEvent> {
    parse_anthropic_event(data)
}

#[test]
fn message_start_reads_all_four_usage_terms_without_taking_the_cache_out_of_the_input() {
    let event = parse(
        r#"{"type":"message_start","message":{"usage":{"input_tokens":100,"output_tokens":1,"cache_read_input_tokens":40,"cache_creation_input_tokens":7}}}"#,
    );
    assert_eq!(
        event,
        Some(AnthropicEvent::MessageStart(Usage {
            input_tokens: 100,
            output_tokens: 1,
            cache_read_tokens: 40,
            cache_write_tokens: 7,
            ..Usage::default()
        }))
    );
    let missing = parse(r#"{"type":"message_start","message":{"usage":{"input_tokens":3}}}"#);
    assert_eq!(
        missing,
        Some(AnthropicEvent::MessageStart(Usage {
            input_tokens: 3,
            ..Usage::default()
        }))
    );
    assert_eq!(parse(r#"{"type":"message_start","message":{}}"#), None);
}

#[test]
fn a_block_start_names_its_type_and_only_a_tool_use_carries_an_id_and_name() {
    assert_eq!(
        parse(
            r#"{"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_1","name":"Read"}}"#
        ),
        Some(AnthropicEvent::BlockStart {
            index: 2,
            block: AnthropicBlockType::ToolUse,
            id: "toolu_1".into(),
            name: "Read".into(),
        })
    );
    assert_eq!(
        parse(
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","id":"x","name":"y"}}"#
        ),
        Some(AnthropicEvent::BlockStart {
            index: 0,
            block: AnthropicBlockType::Text,
            id: String::new(),
            name: String::new(),
        })
    );
    assert!(matches!(
        parse(
            r#"{"type":"content_block_start","index":1,"content_block":{"type":"thinking","thinking":""}}"#
        ),
        Some(AnthropicEvent::BlockStart {
            block: AnthropicBlockType::Thinking,
            ..
        })
    ));
}

#[test]
fn an_unmodelled_block_type_or_a_non_integer_index_is_no_event() {
    assert_eq!(
        parse(
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"redacted_thinking","data":"x"}}"#
        ),
        None
    );
    assert_eq!(
        parse(
            r#"{"type":"content_block_start","index":"0","content_block":{"type":"text","text":""}}"#
        ),
        None
    );
    assert_eq!(parse(r#"{"type":"content_block_stop","index":"0"}"#), None);
    assert_eq!(
        parse(r#"{"type":"content_block_stop","index":3}"#),
        Some(AnthropicEvent::BlockStop(3))
    );
}

#[test]
fn each_delta_type_reads_its_own_member() {
    for (kind, key, want) in [
        ("text_delta", "text", AnthropicDelta::Text("v".into())),
        (
            "thinking_delta",
            "thinking",
            AnthropicDelta::Thinking("v".into()),
        ),
        (
            "signature_delta",
            "signature",
            AnthropicDelta::Signature("v".into()),
        ),
        (
            "input_json_delta",
            "partial_json",
            AnthropicDelta::InputJson("v".into()),
        ),
    ] {
        let data = format!(
            r#"{{"type":"content_block_delta","index":4,"delta":{{"type":"{kind}","{key}":"v"}}}}"#
        );
        assert_eq!(
            parse(&data),
            Some(AnthropicEvent::BlockDelta {
                index: 4,
                delta: Some(want),
            }),
            "{kind}"
        );
    }
}

#[test]
fn a_delta_of_unknown_type_or_missing_its_member_carries_nothing() {
    for delta in [
        r#"{"type":"citations_delta","citation":{}}"#,
        r#"{"type":"text_delta","thinking":"wrong member"}"#,
    ] {
        let data = format!(r#"{{"type":"content_block_delta","index":0,"delta":{delta}}}"#);
        assert_eq!(
            parse(&data),
            Some(AnthropicEvent::BlockDelta {
                index: 0,
                delta: None,
            })
        );
    }
}

#[test]
fn message_delta_maps_the_stop_reason_and_reads_the_output_or_zero() {
    for (reason, want) in [
        (r#""max_tokens""#, StopReason::Length),
        (r#""tool_use""#, StopReason::ToolUse),
        (r#""end_turn""#, StopReason::Stop),
        (r#""anything""#, StopReason::Stop),
        ("null", StopReason::Stop),
    ] {
        let data = format!(
            r#"{{"type":"message_delta","delta":{{"stop_reason":{reason}}},"usage":{{"output_tokens":4}}}}"#
        );
        assert_eq!(
            parse(&data),
            Some(AnthropicEvent::MessageDelta {
                stop: want,
                output_tokens: 4,
            }),
            "{reason}"
        );
    }
    assert_eq!(
        parse(r#"{"type":"message_delta"}"#),
        Some(AnthropicEvent::MessageDelta {
            stop: StopReason::Stop,
            output_tokens: 0,
        })
    );
}

#[test]
fn an_error_event_carries_its_message_or_the_literal() {
    assert_eq!(
        parse(r#"{"type":"error","error":{"type":"overloaded_error","message":"overloaded"}}"#),
        Some(AnthropicEvent::ApiError("overloaded".into()))
    );
    assert_eq!(
        parse(r#"{"type":"error","error":{}}"#),
        Some(AnthropicEvent::ApiError(API_ERROR_REASON.into()))
    );
}

#[test]
fn pings_and_malformed_payloads_are_no_event() {
    assert_eq!(
        parse(r#"{"type":"message_stop"}"#),
        Some(AnthropicEvent::MessageStop)
    );
    for data in [
        r#"{"type":"ping"}"#,
        "not json at all",
        "[1,2,3]",
        r#"{"nope":1}"#,
        r#"{"type":5}"#,
    ] {
        assert_eq!(parse(data), None, "{data}");
    }
}

#[test]
fn the_empty_response_reason_names_the_raw_body_or_takes_its_error_message() {
    assert_eq!(anthropic_empty_response_reason(""), EMPTY_RESPONSE_REASON);
    assert_eq!(
        anthropic_empty_response_reason("<html>502</html>"),
        "anthropic: empty response (16 raw bytes, no SSE events)"
    );
    assert_eq!(
        anthropic_empty_response_reason(r#"{"type":"error","error":{"message":"overloaded"}}"#),
        "overloaded"
    );
    assert_eq!(
        anthropic_empty_response_reason(r#"{"type":"error"}"#),
        API_ERROR_REASON
    );
}
