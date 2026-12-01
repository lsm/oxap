use oxap_provider::{SseError, SseEvent, SseLimits, SseParser};

fn feed(parser: &mut SseParser, chunk: &str) -> Vec<SseEvent> {
    parser.feed(chunk.as_bytes()).expect("feed")
}

fn event(event_type: Option<&str>, data: &str) -> SseEvent {
    SseEvent {
        event_type: event_type.map(str::to_owned),
        data: data.to_owned(),
    }
}

fn limited(line_bytes: usize, event_bytes: usize) -> SseParser {
    SseParser::with_limits(SseLimits {
        line_bytes,
        event_bytes,
    })
}

#[test]
fn a_blank_line_separates_events_and_runs_of_blank_lines_are_no_ops() {
    let mut parser = SseParser::new();
    assert_eq!(
        feed(&mut parser, "data: first\n\n\n\ndata: second\n\n"),
        [event(None, "first"), event(None, "second")]
    );
}

#[test]
fn no_blank_line_means_no_event() {
    let mut parser = SseParser::new();
    assert!(feed(&mut parser, "data: hello\n").is_empty());
    assert_eq!(feed(&mut parser, "\n"), [event(None, "hello")]);
}

#[test]
fn data_lines_join_with_a_newline_and_empty_ones_still_count() {
    let mut parser = SseParser::new();
    assert_eq!(
        feed(&mut parser, "data: a\ndata: b\n\n"),
        [event(None, "a\nb")]
    );
    assert_eq!(
        feed(&mut parser, "data\ndata: value\n\n"),
        [event(None, "\nvalue")]
    );
    assert_eq!(
        feed(&mut parser, "data:\ndata: value\n\n"),
        [event(None, "\nvalue")]
    );
    assert_eq!(feed(&mut parser, "data\n\n"), [event(None, "")]);
}

#[test]
fn an_event_with_no_data_emits_nothing_and_keeps_its_type() {
    let mut parser = SseParser::new();
    assert!(feed(&mut parser, "event: stale\n\n").is_empty());
    assert_eq!(
        feed(&mut parser, "data: value\n\n"),
        [event(Some("stale"), "value")]
    );
    assert_eq!(feed(&mut parser, "data: b\n\n"), [event(None, "b")]);
}

#[test]
fn a_colonless_event_field_has_a_present_empty_type() {
    let mut parser = SseParser::new();
    assert_eq!(
        feed(&mut parser, "event: stale\nevent\ndata: value\n\n"),
        [event(Some(""), "value")]
    );
}

#[test]
fn field_parsing_strips_one_space_splits_once_and_drops_the_rest() {
    let mut parser = SseParser::new();
    assert_eq!(feed(&mut parser, "data:  two\n\n"), [event(None, " two")]);
    assert_eq!(
        feed(&mut parser, "data: key:value:more\n\n"),
        [event(None, "key:value:more")]
    );
    assert_eq!(
        feed(
            &mut parser,
            ": c\nevent: update\ndata: first\ndata\ndata: third\nunknown\nid: 7\nretry: 10\n\n"
        ),
        [event(Some("update"), "first\n\nthird")]
    );
}

#[test]
fn carriage_returns_end_lines_and_crlf_is_one_delimiter_across_chunks() {
    let mut parser = SseParser::new();
    for chunk in [
        "event: update\r",
        "\ndata: first\r",
        "\ndata\r",
        "\ndata: third\r",
    ] {
        assert!(feed(&mut parser, chunk).is_empty());
    }
    assert_eq!(
        feed(&mut parser, "\n\r"),
        [event(Some("update"), "first\n\nthird")]
    );
    assert!(feed(&mut parser, "\n").is_empty());

    let mut lone = SseParser::new();
    assert_eq!(
        feed(
            &mut lone,
            "event: update\rdata: first\rdata\rdata: third\r\r"
        ),
        [event(Some("update"), "first\n\nthird")]
    );
}

#[test]
fn framing_is_independent_of_where_the_chunks_split() {
    let fixture = "event: update\ndata: first\ndata\ndata: third\nunknown\n\n";
    for split in 0..=fixture.len() {
        let mut parser = SseParser::new();
        let mut events = feed(&mut parser, &fixture[..split]);
        events.extend(feed(&mut parser, &fixture[split..]));
        assert_eq!(
            events,
            [event(Some("update"), "first\n\nthird")],
            "split {split}"
        );
    }
}

#[test]
fn a_line_of_exactly_the_limit_is_accepted_and_one_byte_over_is_refused() {
    let mut parser = limited(4, 32);
    assert_eq!(parser.feed(b"abcd"), Ok(vec![]));
    assert_eq!(parser.feed(b"e"), Err(SseError::LineTooLarge));
}

#[test]
fn the_event_limit_counts_type_data_and_separators() {
    let mut parser = limited(32, 8);
    assert!(parser.feed(b"event: type\n").is_ok());
    assert_eq!(parser.feed(b"data: value\n"), Err(SseError::EventTooLarge));

    let mut parser = limited(64, 3);
    assert!(parser.feed(b"data: xxx\n").is_ok());
    assert_eq!(parser.feed(b"data: x\n"), Err(SseError::EventTooLarge));

    let mut parser = limited(64, 8);
    assert!(parser.feed(b"data: 1234\nevent: type\n").is_ok());
    let mut parser = limited(64, 8);
    assert_eq!(
        parser.feed(b"data: 1234\nevent: types\n"),
        Err(SseError::EventTooLarge)
    );
}

#[test]
fn a_refused_line_is_kept_and_refused_again_until_reset() {
    let mut parser = limited(64, 3);
    assert_eq!(
        parser.feed(b"data: xx\ndata: xxx\n"),
        Err(SseError::EventTooLarge)
    );
    assert_eq!(parser.feed(b"\n"), Err(SseError::EventTooLarge));
}

#[test]
fn reset_drops_the_event_in_progress_and_recovers_after_a_refusal() {
    let mut parser = SseParser::new();
    feed(&mut parser, "event: test\ndata: partial");
    parser.reset();
    assert_eq!(
        feed(&mut parser, "data: complete\n\n"),
        [event(None, "complete")]
    );

    let mut parser = limited(9, 3);
    assert_eq!(parser.feed(b"1234567890"), Err(SseError::LineTooLarge));
    parser.reset();
    assert_eq!(
        parser.feed(b"data: xx\ndata: x\n"),
        Err(SseError::EventTooLarge)
    );
    parser.reset();
    assert_eq!(feed(&mut parser, "data: ok\n\n"), [event(None, "ok")]);
}

#[test]
fn errors_render_the_go_spellings_and_defaults_are_the_standard_limits() {
    assert_eq!(SseError::LineTooLarge.to_string(), "sse line too large");
    assert_eq!(SseError::EventTooLarge.to_string(), "sse event too large");
    let parser = limited(0, 0);
    assert_eq!(parser.limits(), SseLimits::default());
    assert_eq!(
        SseLimits::default(),
        SseLimits {
            line_bytes: 1024 * 1024,
            event_bytes: 4 * 1024 * 1024
        }
    );
    let mut parser = SseParser::new();
    assert!(parser.feed(&vec![b'x'; 1024 * 1024]).is_ok());
}

#[test]
fn a_provider_error_event_and_the_done_sentinel_arrive_byte_by_byte() {
    let input = "event: error\ndata: {\"error\":{\"message\":\"bad\"}}\n\ndata: [DONE]\n\n";
    let mut parser = SseParser::new();
    let mut events = Vec::new();
    for byte in input.as_bytes() {
        events.extend(parser.feed(std::slice::from_ref(byte)).expect("feed"));
    }
    assert_eq!(
        events,
        [
            event(Some("error"), "{\"error\":{\"message\":\"bad\"}}"),
            event(None, "[DONE]")
        ]
    );
}
