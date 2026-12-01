use oxap_provider::{
    AnthropicStream, AssistantBlock, AssistantMessage, Event, EventKind, Model, StopReason,
    ThinkingPart, API_ERROR_REASON, EMPTY_RESPONSE_REASON,
};

fn model() -> Model {
    Model {
        id: "claude-sonnet-4-5".into(),
        api: "anthropic-messages".into(),
        provider: "anthropic".into(),
        max_tokens: 30000,
        ..Model::default()
    }
}

fn run_with(raw_body: &str, frames: &[String]) -> Vec<Event> {
    let mut stream = AnthropicStream::new(model(), || 42);
    let mut events = vec![stream.start()];
    for frame in frames {
        if !stream.push(frame, &mut events) {
            return events;
        }
    }
    stream.finish(raw_body, &mut events);
    events
}

fn run(frames: &[String]) -> Vec<Event> {
    run_with("", frames)
}

fn block_start(index: i64, block: &str) -> String {
    format!(r#"{{"type":"content_block_start","index":{index},"content_block":{block}}}"#)
}

fn delta(index: i64, delta: &str) -> String {
    format!(r#"{{"type":"content_block_delta","index":{index},"delta":{delta}}}"#)
}

fn stop(index: i64) -> String {
    format!(r#"{{"type":"content_block_stop","index":{index}}}"#)
}

fn text_start(index: i64) -> String {
    block_start(index, r#"{"type":"text","text":""}"#)
}

fn text_delta(index: i64, text: &str) -> String {
    delta(
        index,
        &format!(r#"{{"type":"text_delta","text":"{text}"}}"#),
    )
}

fn thinking_start(index: i64) -> String {
    block_start(index, r#"{"type":"thinking","thinking":""}"#)
}

fn thinking_delta(index: i64, text: &str) -> String {
    delta(
        index,
        &format!(r#"{{"type":"thinking_delta","thinking":"{text}"}}"#),
    )
}

fn signature_delta(index: i64, text: &str) -> String {
    delta(
        index,
        &format!(r#"{{"type":"signature_delta","signature":"{text}"}}"#),
    )
}

fn text_block(index: i64, text: &str) -> Vec<String> {
    vec![text_start(index), text_delta(index, text), stop(index)]
}

fn kinds(events: &[Event]) -> Vec<&'static str> {
    events.iter().map(|event| event.kind().as_str()).collect()
}

fn count(events: &[Event], kind: EventKind) -> usize {
    events.iter().filter(|event| event.kind() == kind).count()
}

fn done(events: &[Event]) -> &AssistantMessage {
    match events.last() {
        Some(Event::Done { message }) => message,
        other => panic!("the stream ended with {other:?}, want done"),
    }
}

fn error(events: &[Event]) -> &str {
    match events.last() {
        Some(Event::Error { reason }) => reason,
        other => panic!("the stream ended with {other:?}, want an error"),
    }
}

fn text_of(block: &AssistantBlock) -> &str {
    match block {
        AssistantBlock::Text(part) => &part.text,
        other => panic!("the block = {other:?}, want text"),
    }
}

fn thinking_of(block: &AssistantBlock) -> &ThinkingPart {
    match block {
        AssistantBlock::Thinking(part) => part,
        other => panic!("the block = {other:?}, want thinking"),
    }
}

fn thinking_end(events: &[Event]) -> (usize, &AssistantMessage) {
    events
        .iter()
        .find_map(|event| match event {
            Event::ThinkingEnd {
                content_index,
                partial,
                ..
            } => Some((*content_index, partial)),
            _ => None,
        })
        .expect("a thinking end")
}

fn frames(groups: &[Vec<String>]) -> Vec<String> {
    groups.concat()
}

#[test]
fn a_text_block_emits_start_deltas_and_an_end_carrying_the_whole_block() {
    let events = run(&[
        text_start(0),
        text_delta(0, "one"),
        text_delta(0, "two"),
        stop(0),
    ]);
    assert_eq!(
        kinds(&events),
        [
            "start",
            "text_start",
            "text_delta",
            "text_delta",
            "text_end",
            "done"
        ]
    );
    assert!(events
        .iter()
        .any(|event| matches!(event, Event::TextEnd { text, .. } if text == "onetwo")));
    let message = done(&events);
    assert_eq!(message.model, "claude-sonnet-4-5");
    assert_eq!(message.timestamp, 42);
}

#[test]
fn signature_deltas_accumulate_onto_the_thinking_block_without_an_event_of_their_own() {
    let events = run(&[
        thinking_start(0),
        thinking_delta(0, "pondering"),
        signature_delta(0, "s1"),
        signature_delta(0, "s2"),
        stop(0),
    ]);
    assert_eq!(
        kinds(&events),
        [
            "start",
            "thinking_start",
            "thinking_delta",
            "thinking_end",
            "done"
        ]
    );
    let part = thinking_of(&done(&events).content[0]);
    assert_eq!(part.thinking, "pondering");
    assert_eq!(part.signature, "s1s2");
}

#[test]
fn a_thinking_block_with_no_signature_carries_none() {
    let events = run(&[thinking_start(0), thinking_delta(0, "t"), stop(0)]);
    assert_eq!(thinking_of(&done(&events).content[0]).signature, "");
}

#[test]
fn a_thinking_end_carries_every_ended_part_so_its_signature_is_readable() {
    let events = run(&frames(&[
        text_block(0, "first"),
        vec![
            thinking_start(1),
            thinking_delta(1, "pondering"),
            signature_delta(1, "sig-9"),
            stop(1),
        ],
    ]));
    let (index, partial) = thinking_end(&events);
    assert_eq!(index, 1);
    assert_eq!(partial.content.len(), 2);
    assert_eq!(text_of(&partial.content[0]), "first");
    assert_eq!(thinking_of(&partial.content[1]).signature, "sig-9");
    assert_eq!(partial.content, done(&events).content);
}

#[test]
fn content_indexes_count_completed_blocks_not_wire_indexes() {
    let events = run(&frames(&[text_block(7, "first"), text_block(3, "second")]));
    let indexes: Vec<usize> = events
        .iter()
        .filter_map(|event| match event {
            Event::TextStart { content_index, .. } | Event::TextDelta { content_index, .. } => {
                Some(*content_index)
            }
            _ => None,
        })
        .collect();
    assert_eq!(indexes, [0, 0, 1, 1]);
    let content = &done(&events).content;
    assert_eq!(text_of(&content[0]), "first");
    assert_eq!(text_of(&content[1]), "second");
}

#[test]
fn a_delta_for_an_unknown_block_is_dropped() {
    let events = run(&frames(&[
        vec![text_delta(4, "orphan")],
        text_block(0, "kept"),
    ]));
    assert_eq!(count(&events, EventKind::TextDelta), 1);
    assert_eq!(text_of(&done(&events).content[0]), "kept");
}

#[test]
fn an_unmodelled_block_type_is_skipped_not_an_error() {
    let events = run(&frames(&[
        vec![block_start(0, r#"{"type":"redacted_thinking","data":"x"}"#)],
        text_block(1, "kept"),
    ]));
    assert_eq!(count(&events, EventKind::TextStart), 1);
    assert_eq!(count(&events, EventKind::Error), 0);
}

#[test]
fn a_tool_use_block_assembles_its_arguments_and_ends_at_its_final_position() {
    let events = run(&frames(&[
        text_block(0, "before"),
        vec![
            block_start(1, r#"{"type":"tool_use","id":"toolu_1","name":"Read"}"#),
            delta(
                1,
                r#"{"type":"input_json_delta","partial_json":"{\"path\":"}"#,
            ),
            delta(1, r#"{"type":"input_json_delta","partial_json":"\"a\"}"}"#),
            stop(1),
        ],
    ]));
    assert!(events.iter().any(|event| matches!(event,
        Event::ToolCallStart { content_index: 1, id, name, .. } if id == "toolu_1" && name == "Read")));
    assert_eq!(count(&events, EventKind::ToolCallDelta), 2);
    let (index, call) = events
        .iter()
        .find_map(|event| match event {
            Event::ToolCallEnd {
                content_index,
                tool_call,
                ..
            } => Some((*content_index, tool_call)),
            _ => None,
        })
        .expect("a tool call end");
    assert_eq!(index, 1);
    assert_eq!(call.arguments, r#"{"path":"a"}"#);
    assert_eq!(call.thought_signature, None);
    assert_eq!(
        done(&events).content[1],
        AssistantBlock::ToolCall(call.clone())
    );
}

#[test]
fn message_start_usage_keeps_the_cache_out_of_the_input_and_the_total_counts_it() {
    let events = run(&frames(&[
        vec![r#"{"type":"message_start","message":{"usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":90,"cache_creation_input_tokens":9}}}"#.to_owned()],
        text_block(0, "x"),
    ]));
    let usage = done(&events).usage;
    assert_eq!(usage.input_tokens, 10);
    assert_eq!(usage.cache_read_tokens, 90);
    assert_eq!(usage.cache_write_tokens, 9);
    assert_eq!(usage.total_tokens, 114);
}

#[test]
fn a_message_delta_reassigns_the_output_and_prices_the_usage() {
    let mut priced = model();
    priced.cost.input = 1_000_000.0;
    priced.cost.output = 2_000_000.0;
    let mut stream = AnthropicStream::new(priced, || 0);
    let mut events = Vec::new();
    for frame in frames(&[
        vec![
            r#"{"type":"message_start","message":{"usage":{"input_tokens":3,"output_tokens":5}}}"#
                .to_owned(),
        ],
        text_block(0, "x"),
        vec![r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"}}"#.to_owned()],
    ]) {
        stream.push(&frame, &mut events);
    }
    stream.finish("", &mut events);
    let usage = done(&events).usage;
    assert_eq!(usage.output_tokens, 0);
    assert_eq!(usage.input_tokens, 3);
    assert_eq!(usage.cost.total, 3.0);
}

#[test]
fn the_stop_reason_maps_max_tokens_and_tool_use_and_everything_else_is_stop() {
    for (finish, want) in [
        ("max_tokens", StopReason::Length),
        ("tool_use", StopReason::ToolUse),
        ("end_turn", StopReason::Stop),
        ("anything", StopReason::Stop),
    ] {
        let events = run(&frames(&[
            text_block(0, "x"),
            vec![format!(
                r#"{{"type":"message_delta","delta":{{"stop_reason":"{finish}"}},"usage":{{"output_tokens":4}}}}"#
            )],
        ]));
        let message = done(&events);
        assert_eq!(message.stop_reason, want, "{finish}");
        assert_eq!(message.usage.output_tokens, 4);
    }
}

#[test]
fn an_empty_response_is_an_error_not_an_empty_text_block() {
    let events = run(&[r#"{"type":"message_stop"}"#.to_owned()]);
    assert_eq!(error(&events), EMPTY_RESPONSE_REASON);
    assert_eq!(count(&events, EventKind::Done), 0);
}

#[test]
fn the_empty_response_error_names_the_raw_body_or_takes_its_error_message() {
    let html = run_with("<html>502</html>", &[]);
    assert_eq!(
        error(&html),
        "anthropic: empty response (16 raw bytes, no SSE events)"
    );
    let body = run_with(r#"{"type":"error","error":{"message":"overloaded"}}"#, &[]);
    assert_eq!(error(&body), "overloaded");
    let bare = run_with(r#"{"type":"error"}"#, &[]);
    assert_eq!(error(&bare), API_ERROR_REASON);
}

#[test]
fn unterminated_text_still_becomes_a_block_without_an_end_event() {
    let events = run(&[text_start(0), text_delta(0, "unfinished")]);
    assert_eq!(text_of(&done(&events).content[0]), "unfinished");
    assert_eq!(count(&events, EventKind::TextEnd), 0);
}

#[test]
fn an_error_event_ends_the_stream_with_its_message_or_the_literal() {
    let events = run(&frames(&[
        vec![
            r#"{"type":"error","error":{"type":"overloaded_error","message":"overloaded"}}"#
                .to_owned(),
        ],
        text_block(0, "never"),
    ]));
    assert_eq!(kinds(&events), ["start", "error"]);
    assert_eq!(error(&events), "overloaded");
    let bare = run(&[r#"{"type":"error","error":{}}"#.to_owned()]);
    assert_eq!(error(&bare), API_ERROR_REASON);
}

#[test]
fn pings_malformed_payloads_and_non_integer_indexes_are_skipped() {
    let events = run(&frames(&[
        vec![
            r#"{"type":"ping"}"#.to_owned(),
            "not json at all".to_owned(),
            "[1,2,3]".to_owned(),
            r#"{"nope":1}"#.to_owned(),
            r#"{"type":5}"#.to_owned(),
            block_start(0, r#"{"type":"thinking","thinking":""}"#)
                .replace(r#""index":0"#, r#""index":"0""#),
            thinking_delta(0, "dropped"),
        ],
        text_block(1, "x"),
    ]));
    assert_eq!(
        kinds(&events),
        ["start", "text_start", "text_delta", "text_end", "done"]
    );
}
