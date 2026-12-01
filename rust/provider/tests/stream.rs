use oxap_provider::{
    AssistantBlock, AssistantMessage, Cost, Event, Model, OpenAiStream, StopReason, TextPart,
    ThinkingPart, Usage,
};

fn model() -> Model {
    Model {
        id: "local-model".into(),
        api: "openai-completions".into(),
        provider: "local".into(),
        ..Model::default()
    }
}

fn run(model: Model, data: &[&str]) -> Vec<Event> {
    let mut stream = OpenAiStream::new(model, || 42);
    let mut events = vec![stream.start()];
    for chunk in data {
        stream.push(chunk, &mut events);
    }
    stream.finish(&mut events);
    events
}

fn content(text: &str) -> String {
    format!(r#"{{"choices":[{{"delta":{{"content":"{text}"}}}}]}}"#)
}

fn reasoning(field: &str, text: &str) -> String {
    format!(r#"{{"choices":[{{"delta":{{"{field}":"{text}"}}}}]}}"#)
}

fn lifecycle(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|event| {
            let index = match event {
                Event::TextStart { content_index, .. }
                | Event::TextDelta { content_index, .. }
                | Event::TextEnd { content_index, .. }
                | Event::ThinkingStart { content_index, .. }
                | Event::ThinkingDelta { content_index, .. }
                | Event::ThinkingEnd { content_index, .. } => content_index,
                _ => return None,
            };
            Some(format!("{} {index}", event.kind().as_str()))
        })
        .collect()
}

fn done(events: &[Event]) -> &AssistantMessage {
    match events.last() {
        Some(Event::Done { message }) => message,
        other => panic!("the stream ended with {other:?}, want done"),
    }
}

#[test]
fn the_stream_opens_with_a_zero_usage_start_naming_the_model() {
    let events = run(model(), &[]);
    let Event::Start { partial } = &events[0] else {
        panic!("first event = {:?}", events[0]);
    };
    assert_eq!(partial.usage, Usage::default());
    assert_eq!(partial.stop_reason, StopReason::Stop);
    assert_eq!(
        (partial.model.as_str(), partial.timestamp),
        ("local-model", 42)
    );
}

#[test]
fn text_deltas_sit_inside_one_part_and_its_end_carries_the_whole() {
    let events = run(model(), &[&content("Hel"), &content("lo")]);
    assert_eq!(
        lifecycle(&events),
        ["text_start 0", "text_delta 0", "text_delta 0", "text_end 0"]
    );
    let deltas: String = events
        .iter()
        .filter_map(|event| match event {
            Event::TextDelta { delta, .. } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(deltas, "Hello");
    assert!(events.iter().any(|event| matches!(
        event,
        Event::TextEnd { text, partial, .. }
            if text == "Hello" && partial.content == [AssistantBlock::Text(TextPart { text: "Hello".into() })]
    )));
    assert_eq!(
        done(&events).content,
        [AssistantBlock::Text(TextPart {
            text: "Hello".into()
        })]
    );
}

#[test]
fn a_stream_that_produced_nothing_still_yields_one_empty_text_part() {
    let events = run(model(), &["[DONE]"]);
    assert_eq!(
        done(&events).content,
        [AssistantBlock::Text(TextPart::default())]
    );
    assert!(lifecycle(&events).is_empty());
}

#[test]
fn parts_take_indices_in_wire_order_and_never_share_one() {
    let events = run(
        model(),
        &[&reasoning("reasoning_content", "think"), &content("answer")],
    );
    assert_eq!(
        lifecycle(&events),
        [
            "thinking_start 0",
            "thinking_delta 0",
            "thinking_end 0",
            "text_start 1",
            "text_delta 1",
            "text_end 1"
        ]
    );
    let reversed = run(
        model(),
        &[&content("answer"), &reasoning("reasoning_content", "think")],
    );
    assert_eq!(
        lifecycle(&reversed),
        [
            "text_start 0",
            "text_delta 0",
            "text_end 0",
            "thinking_start 1",
            "thinking_delta 1",
            "thinking_end 1"
        ]
    );
}

#[test]
fn the_thinking_block_carries_the_field_name_it_saw_as_its_signature() {
    let events = run(model(), &[&reasoning("reasoning", "pondering")]);
    assert_eq!(
        done(&events).content,
        [AssistantBlock::Thinking(ThinkingPart {
            thinking: "pondering".into(),
            signature: "reasoning".into()
        })]
    );
}

#[test]
fn kimi_thinking_arrives_as_one_delta_after_the_text_when_the_stream_ends() {
    let kimi = Model {
        provider: "kimi".into(),
        ..model()
    };
    let events = run(
        kimi,
        &[
            &reasoning("reasoning_content", "pl"),
            &reasoning("reasoning_content", "an"),
            &content("answer"),
        ],
    );
    assert_eq!(
        lifecycle(&events),
        [
            "text_start 0",
            "text_delta 0",
            "text_end 0",
            "thinking_start 1",
            "thinking_delta 1",
            "thinking_end 1"
        ]
    );
    assert!(events
        .iter()
        .any(|event| matches!(event, Event::ThinkingDelta { delta, .. } if delta == "plan")));
    let plain = run(
        model(),
        &[
            &reasoning("reasoning_content", "pl"),
            &reasoning("reasoning_content", "an"),
        ],
    );
    assert_eq!(
        lifecycle(&plain),
        [
            "thinking_start 0",
            "thinking_delta 0",
            "thinking_delta 0",
            "thinking_end 0"
        ]
    );
}

#[test]
fn the_terminal_backfills_a_zero_total_prices_the_usage_and_keeps_the_stop_reason() {
    let priced = Model {
        cost: Cost {
            input: 1.0,
            output: 2.0,
            ..Cost::default()
        },
        ..model()
    };
    let events = run(
        priced,
        &[
            &content("x"),
            r#"{"choices":[{"finish_reason":"length"}],"usage":{"prompt_tokens":1000000,"completion_tokens":500000}}"#,
        ],
    );
    let message = done(&events);
    assert_eq!(message.usage.total_tokens, 1_500_000);
    assert_eq!(
        (message.usage.cost.input, message.usage.cost.output),
        (1.0, 1.0)
    );
    assert_eq!(message.stop_reason, StopReason::Length);
    let reported = run(
        model(),
        &[r#"{"usage":{"prompt_tokens":10,"completion_tokens":4,"total_tokens":99}}"#],
    );
    assert_eq!(done(&reported).usage.total_tokens, 99);
}
