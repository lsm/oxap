use oxap_provider::{parse_google_event, GoogleEvent, GooglePart, StopReason};

fn parts(data: &str) -> Vec<GooglePart> {
    parse_google_event(data).expect("event").parts
}

fn text(text: &str, thinking: bool, thought_signature: Option<&str>) -> GooglePart {
    GooglePart::Text {
        text: text.into(),
        thinking,
        thought_signature: thought_signature.map(Into::into),
    }
}

fn call(id: Option<&str>, name: &str, arguments: &str, signature: Option<&str>) -> GooglePart {
    GooglePart::ToolCall {
        id: id.map(Into::into),
        name: name.into(),
        arguments: arguments.into(),
        thought_signature: signature.map(Into::into),
    }
}

#[test]
fn a_text_part_is_answer_text_and_a_thought_part_is_thinking_with_its_signature() {
    assert_eq!(
        parts(r#"{"candidates":[{"content":{"parts":[{"text":"Hello world"}]}}]}"#),
        vec![text("Hello world", false, None)]
    );
    assert_eq!(
        parts(
            r#"{"candidates":[{"content":{"parts":[{"text":"Thinking...","thought":true,"thoughtSignature":"sig123"}]}}]}"#
        ),
        vec![text("Thinking...", true, Some("sig123"))]
    );
}

#[test]
fn a_function_call_carries_its_id_name_signature_and_compact_arguments_in_wire_order() {
    assert_eq!(
        parts(
            r#"{"candidates":[{"content":{"parts":[{"functionCall":{"name":"bash","args":{"cmd":"ls -la"}}}]}}]}"#
        ),
        vec![call(None, "bash", r#"{"cmd":"ls -la"}"#, None)]
    );
    assert_eq!(
        parts(
            r#"{"candidates":[{"content":{"parts":[{"functionCall":{"id":"call_123","name":"get_weather","args":{"city":"Tokyo"}},"thoughtSignature":"c2lnbmF0dXJlMTIz"}]}}]}"#
        ),
        vec![call(
            Some("call_123"),
            "get_weather",
            r#"{"city":"Tokyo"}"#,
            Some("c2lnbmF0dXJlMTIz")
        )]
    );
    assert_eq!(
        parts(
            r#"{"candidates":[{"content":{"parts":[{"functionCall":{"name":"f","args": { "z" : [1, 2], "a" : "x  \" y" }}}]}}]}"#
        ),
        vec![call(None, "f", r#"{"z":[1,2],"a":"x  \" y"}"#, None)]
    );
}

#[test]
fn a_function_call_without_args_has_empty_arguments_and_one_with_empty_args_has_an_empty_object() {
    assert_eq!(
        parts(
            r#"{"candidates":[{"content":{"parts":[{"functionCall":{"name":"a","args":{}}},{"functionCall":{"name":"b"}},{"functionCall":{}}]}}]}"#
        ),
        vec![
            call(None, "a", "{}", None),
            call(None, "b", "", None),
            call(None, "", "", None)
        ]
    );
}

#[test]
fn parts_keep_their_order_and_empty_or_unreadable_parts_are_dropped() {
    assert_eq!(
        parts(
            r#"{"candidates":[{"content":{"parts":[{"text":"Let me help you."},{"text":""},{"text":3,"functionCall":{"name":"lost"}},{"functionCall":"x"},7,{"functionCall":{"name":"search","args":{"query":"test"}}},{"text":"Done.","thought":"yes"}]}}]}"#
        ),
        vec![
            text("Let me help you.", false, None),
            call(None, "search", r#"{"query":"test"}"#, None),
            text("Done.", false, None)
        ]
    );
}

#[test]
fn only_the_first_candidate_is_read() {
    assert_eq!(
        parts(
            r#"{"candidates":[{"content":{"parts":[{"text":"one"}]}},{"content":{"parts":[{"text":"two"}]}}]}"#
        ),
        vec![text("one", false, None)]
    );
}

#[test]
fn usage_adds_thought_tokens_to_output_and_the_finish_reason_maps_to_a_stop_reason() {
    let event = parse_google_event(
        r#"{"candidates":[{"finishReason":"MAX_TOKENS","content":{"parts":[{"text":"partial"}]}}],"usageMetadata":{"promptTokenCount":10,"candidatesTokenCount":20,"thoughtsTokenCount":5,"totalTokenCount":35}}"#,
    )
    .expect("event");
    assert_eq!(
        (event.input_tokens, event.output_tokens, event.total_tokens),
        (10, 25, 35)
    );
    assert_eq!(event.finish_reason.as_deref(), Some("MAX_TOKENS"));
    assert_eq!(event.stop_reason(), StopReason::Length);
    for (reason, want) in [
        (Some("STOP"), StopReason::Stop),
        (Some("SAFETY"), StopReason::Error),
        (None, StopReason::Stop),
    ] {
        let event = GoogleEvent {
            finish_reason: reason.map(Into::into),
            ..GoogleEvent::default()
        };
        assert_eq!(event.stop_reason(), want, "{reason:?}");
    }
}

#[test]
fn a_frame_that_is_not_a_json_object_is_not_an_event_and_an_empty_object_is_an_empty_one() {
    for data in ["", "not json", "[]", "\"text\"", "{\"a\":"] {
        assert_eq!(parse_google_event(data), None, "{data}");
    }
    assert_eq!(parse_google_event("{}"), Some(GoogleEvent::default()));
    assert_eq!(
        parse_google_event(
            r#"{"candidates":[],"usageMetadata":{"promptTokenCount":-1,"candidatesTokenCount":1.5}}"#
        ),
        Some(GoogleEvent::default())
    );
}
