use oxap_provider::{
    calculate_cost, parse_chunk, Chunk, Cost, ReasoningDetail, StopReason, ToolCallDelta, Usage,
};
use serde_json::Value;

fn parse(data: &str) -> Chunk {
    parse_chunk(data, &Usage::default())
}

#[test]
fn the_done_sentinel_and_malformed_json_yield_an_empty_chunk() {
    assert_eq!(parse("[DONE]"), Chunk::default());
    assert_eq!(parse("{not json"), Chunk::default());
    assert_eq!(parse(r#"{"choices":[]}"#), Chunk::default());
}

#[test]
fn usage_splits_cached_tokens_out_of_the_input_and_keeps_prior_fields() {
    let current = Usage {
        cache_write_tokens: 3,
        ..Usage::default()
    };
    let chunk = parse_chunk(
        r#"{"usage":{"prompt_tokens":100,"prompt_tokens_details":{"cached_tokens":40},"completion_tokens":12,"total_tokens":112}}"#,
        &current,
    );
    let usage = chunk.usage.expect("usage");
    assert_eq!(
        (
            usage.input_tokens,
            usage.cache_read_tokens,
            usage.output_tokens,
            usage.total_tokens,
            usage.cache_write_tokens
        ),
        (60, 40, 12, 112, 3)
    );
    let no_completion = parse_chunk(
        r#"{"usage":{"prompt_tokens":1}}"#,
        &Usage {
            output_tokens: 9,
            ..Usage::default()
        },
    );
    assert_eq!(no_completion.usage.expect("usage").output_tokens, 0);
}

#[test]
fn the_finish_reason_maps_to_the_runtimes_own() {
    for (finish, want) in [
        ("stop", StopReason::Stop),
        ("length", StopReason::Length),
        ("tool_calls", StopReason::ToolUse),
        ("content_filter", StopReason::Error),
        ("anything else", StopReason::Stop),
    ] {
        let data = format!(r#"{{"choices":[{{"finish_reason":"{finish}"}}]}}"#);
        assert_eq!(parse(&data).stop_reason, Some(want), "{finish}");
    }
}

#[test]
fn only_the_first_choice_is_read() {
    let chunk =
        parse(r#"{"choices":[{"delta":{"content":"first"}},{"delta":{"content":"second"}}]}"#);
    assert_eq!(chunk.text_delta, "first");
}

#[test]
fn tool_calls_win_over_thinking_and_thinking_over_text() {
    let chunk = parse(
        r#"{"choices":[{"delta":{"content":"text","reasoning":"thought","tool_calls":[{"index":1,"id":"c1","function":{"name":"f","arguments":"{}"}}]}}]}"#,
    );
    assert_eq!(
        chunk.tool_calls,
        [
            ToolCallDelta::Start {
                api_index: 1,
                id: "c1".into(),
                name: "f".into()
            },
            ToolCallDelta::Arguments {
                api_index: 1,
                arguments: "{}".into()
            }
        ]
    );
    assert!(chunk.has_tool_calls_key);
    assert_eq!(
        (chunk.thinking_delta.as_str(), chunk.text_delta.as_str()),
        ("", "")
    );

    let thinking = parse(r#"{"choices":[{"delta":{"content":"text","reasoning":"thought"}}]}"#);
    assert_eq!(
        (
            thinking.thinking_delta.as_str(),
            thinking.text_delta.as_str()
        ),
        ("thought", "")
    );
}

#[test]
fn the_first_non_empty_reasoning_field_names_the_signature() {
    for field in ["reasoning_content", "reasoning", "reasoning_text"] {
        let chunk = parse(&format!(
            r#"{{"choices":[{{"delta":{{"{field}":"pondering"}}}}]}}"#
        ));
        assert_eq!(chunk.signature_field, field);
        assert_eq!(chunk.thinking_delta, "pondering");
    }
    let both =
        parse(r#"{"choices":[{"delta":{"reasoning_content":"first","reasoning":"second"}}]}"#);
    assert_eq!(both.thinking_delta, "first");
    let empty = parse(r#"{"choices":[{"delta":{"reasoning_content":"","content":"text"}}]}"#);
    assert_eq!(
        (empty.thinking_delta.as_str(), empty.text_delta.as_str()),
        ("", "text")
    );
}

#[test]
fn an_empty_argument_string_and_an_empty_id_are_not_deltas() {
    let chunk = parse(
        r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"","function":{"name":"f","arguments":""}}]}}]}"#,
    );
    assert!(chunk.tool_calls.is_empty());
    assert!(chunk.has_tool_calls_key);
}

#[test]
fn only_an_encrypted_reasoning_detail_with_id_and_data_is_kept() {
    let chunk = parse(
        r#"{"choices":[{"delta":{"reasoning_details":[{"type":"reasoning.encrypted","id":"c1","data":"blob"},{"type":"other","id":"c2","data":"x"},{"type":"reasoning.encrypted","id":"c3","data":""}]}}]}"#,
    );
    let [ReasoningDetail {
        tool_call_id,
        detail_json,
    }] = chunk.reasoning_details.as_slice()
    else {
        panic!("want one detail, got {:?}", chunk.reasoning_details);
    };
    assert_eq!(tool_call_id, "c1");
    let detail: Value = serde_json::from_str(detail_json).expect("detail json");
    assert_eq!(
        detail,
        serde_json::json!({"type": "reasoning.encrypted", "id": "c1", "data": "blob"})
    );
}

#[test]
fn cost_is_tokens_per_million_at_each_rate_and_the_total_sums_them() {
    let usage = Usage {
        input_tokens: 1_000_000,
        output_tokens: 500_000,
        cache_read_tokens: 2_000_000,
        cache_write_tokens: 0,
        ..Usage::default()
    };
    let rates = Cost {
        input: 3.0,
        output: 15.0,
        cache_read: 0.3,
        cache_write: 3.75,
        total: 0.0,
    };
    let cost = calculate_cost(&usage, &rates);
    assert_eq!(
        (cost.input, cost.output, cost.cache_read, cost.cache_write),
        (3.0, 7.5, 0.6, 0.0)
    );
    assert_eq!(cost.total, 3.0 + 7.5 + 0.6);
}
