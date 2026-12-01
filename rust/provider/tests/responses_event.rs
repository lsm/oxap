use oxap_provider::{
    parse_responses_event, ResponsesEvent, ResponsesEventKind, ResponsesItem, Usage,
};

fn parse(data: &str) -> Option<ResponsesEvent> {
    parse_responses_event(data)
}

fn at(index: u64, kind: ResponsesEventKind) -> Option<ResponsesEvent> {
    Some(ResponsesEvent {
        kind,
        output_index: index,
    })
}

fn call_item(arguments: Option<&str>) -> ResponsesItem {
    ResponsesItem {
        item_type: "function_call".to_owned(),
        id: Some("fc_123".to_owned()),
        call_id: Some("call_abc".to_owned()),
        name: Some("bash".to_owned()),
        arguments: arguments.map(str::to_owned),
    }
}

#[test]
fn text_delta_carries_its_text_and_output_index() {
    assert_eq!(
        parse(r#"{"type":"response.output_text.delta","output_index":2,"delta":"Hello"}"#),
        at(2, ResponsesEventKind::TextDelta("Hello".to_owned()))
    );
    assert_eq!(
        parse(r#"{"type":"response.output_text.delta","delta":"Hi"}"#),
        at(0, ResponsesEventKind::TextDelta("Hi".to_owned()))
    );
    assert_eq!(
        parse(r#"{"type":"response.output_text.delta","output_index":0,"delta":7}"#),
        None
    );
}

#[test]
fn output_item_added_and_done_read_the_function_call_item() {
    assert_eq!(
        parse(
            r#"{"type":"response.output_item.added","output_index":1,"item":{"type":"function_call","id":"fc_123","call_id":"call_abc","name":"bash","arguments":""}}"#
        ),
        at(1, ResponsesEventKind::OutputItemAdded(call_item(Some(""))))
    );
    assert_eq!(
        parse(
            r#"{"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","id":"fc_123","call_id":"call_abc","name":"bash","arguments":"{\"cmd\":\"ls\"}"}}"#
        ),
        at(
            0,
            ResponsesEventKind::OutputItemDone(call_item(Some(r#"{"cmd":"ls"}"#)))
        )
    );
}

#[test]
fn an_item_with_missing_members_keeps_an_empty_type_and_no_ids() {
    assert_eq!(
        parse(r#"{"type":"response.output_item.added","item":{"id":5}}"#),
        at(
            0,
            ResponsesEventKind::OutputItemAdded(ResponsesItem {
                item_type: String::new(),
                id: None,
                call_id: None,
                name: None,
                arguments: None,
            })
        )
    );
    assert_eq!(
        parse(r#"{"type":"response.output_item.done","item":"x"}"#),
        None
    );
}

#[test]
fn function_call_arguments_delta_and_done_name_their_item() {
    assert_eq!(
        parse(
            r#"{"type":"response.function_call_arguments.delta","output_index":0,"item_id":"fc_123","delta":"{\"cmd\": \"ls\""}"#
        ),
        at(
            0,
            ResponsesEventKind::FunctionCallArgumentsDelta {
                item_id: "fc_123".to_owned(),
                delta: r#"{"cmd": "ls""#.to_owned(),
            }
        )
    );
    assert_eq!(
        parse(
            r#"{"type":"response.function_call_arguments.done","output_index":0,"item_id":"fc_123","arguments":"{\"cmd\": \"ls -la\"}"}"#
        ),
        at(
            0,
            ResponsesEventKind::FunctionCallArgumentsDone {
                item_id: "fc_123".to_owned(),
                arguments: r#"{"cmd": "ls -la"}"#.to_owned(),
            }
        )
    );
    assert_eq!(
        parse(r#"{"type":"response.function_call_arguments.delta","delta":"x"}"#),
        None
    );
    assert_eq!(
        parse(r#"{"type":"response.function_call_arguments.done","item_id":"fc_123"}"#),
        None
    );
}

#[test]
fn reasoning_delta_and_done_are_read() {
    assert_eq!(
        parse(r#"{"type":"response.reasoning.delta","output_index":0,"delta":"Let me think..."}"#),
        at(
            0,
            ResponsesEventKind::ReasoningDelta("Let me think...".to_owned())
        )
    );
    assert_eq!(
        parse(r#"{"type":"response.reasoning.done","output_index":3}"#),
        at(3, ResponsesEventKind::ReasoningDone)
    );
}

#[test]
fn completed_reads_status_and_sums_input_and_output_tokens() {
    assert_eq!(
        parse(
            r#"{"type":"response.completed","response":{"status":"completed","usage":{"input_tokens":100,"output_tokens":50}}}"#
        ),
        at(
            0,
            ResponsesEventKind::Completed {
                status: Some("completed".to_owned()),
                usage: Some(Usage {
                    input_tokens: 100,
                    output_tokens: 50,
                    total_tokens: 150,
                    ..Usage::default()
                }),
            }
        )
    );
    assert_eq!(
        parse(r#"{"type":"response.completed","response":{"status":"incomplete"}}"#),
        at(
            0,
            ResponsesEventKind::Completed {
                status: Some("incomplete".to_owned()),
                usage: None,
            }
        )
    );
    assert_eq!(
        parse(r#"{"type":"response.completed"}"#),
        at(
            0,
            ResponsesEventKind::Completed {
                status: None,
                usage: None,
            }
        )
    );
}

#[test]
fn done_marker_invalid_json_and_unknown_types_are_not_events() {
    assert_eq!(parse("[DONE]"), None);
    assert_eq!(parse("not valid json"), None);
    assert_eq!(parse(r#"{"type":"unknown.event","output_index":0}"#), None);
    assert_eq!(parse(r#"{"output_index":0}"#), None);
    assert_eq!(parse("[1]"), None);
}
