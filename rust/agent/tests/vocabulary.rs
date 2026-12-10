use oxap_agent::{
    classify, retryable, turn_outcome, Compaction, ErrorClass, Event, Outcome, RunResult,
    Termination, ToolUsage, MAX_CUT_OFF_TOOL_TURNS,
};
use oxap_provider::{AssistantContent, ContentPart, StopReason, TextPart, ToolCall, ToolResult};

fn reply(stop_reason: StopReason, parts: Vec<ContentPart>) -> AssistantContent {
    AssistantContent {
        parts,
        stop_reason,
        api: String::new(),
        provider: String::new(),
        model: String::new(),
    }
}

fn text(body: &str) -> ContentPart {
    ContentPart::Text(TextPart {
        text: body.to_string(),
    })
}

fn call(id: &str, name: &str) -> ToolCall {
    ToolCall {
        id: id.to_string(),
        name: name.to_string(),
        arguments: "{}".to_string(),
        thought_signature: None,
    }
}

fn call_part(id: &str, name: &str) -> ContentPart {
    ContentPart::ToolCall(call(id, name))
}

#[test]
fn every_event_has_its_own_kind_and_only_agent_end_and_run_failed_are_terminal() {
    let result = RunResult {
        messages: Vec::new(),
        final_message: reply(StopReason::Stop, Vec::new()),
        turns: 1,
        usage: Default::default(),
        termination: Termination::Clean,
    };
    let events = [
        Event::AgentStart,
        Event::TurnStart,
        Event::TextDelta("a".into()),
        Event::ReasoningDelta("b".into()),
        Event::ReplyEnd(Default::default()),
        Event::MessageStart(oxap_provider::Message::Assistant(reply(
            StopReason::Stop,
            Vec::new(),
        ))),
        Event::MessageEnd {
            message: oxap_provider::Message::Assistant(reply(StopReason::Stop, Vec::new())),
            steering: false,
        },
        Event::ToolCallGated(call("call_1", "read")),
        Event::ToolCallRequested(call("call_1", "read")),
        Event::ToolCallResolved {
            call: call("call_1", "read"),
            result: ToolResult::default(),
            usage: ToolUsage::default(),
        },
        Event::ToolCallRefused {
            call: call("call_1", "read"),
            result: ToolResult::default(),
            usage: ToolUsage::default(),
        },
        Event::ToolCallCancelled {
            call: call("call_1", "read"),
            result: ToolResult::default(),
        },
        Event::ContextUsage(0),
        Event::TurnEnd(reply(StopReason::Stop, Vec::new())),
        Event::CompactionStart,
        Event::CompactionEnd(Compaction::Cancelled),
        Event::AgentEnd(result),
        Event::RunFailed("boom".into()),
    ];
    let kinds: Vec<&str> = events.iter().map(Event::kind).collect();
    assert_eq!(
        kinds,
        [
            "agent_start",
            "turn_start",
            "text_delta",
            "reasoning_delta",
            "reply_end",
            "message_start",
            "message_end",
            "tool_call_gated",
            "tool_call_requested",
            "tool_call_resolved",
            "tool_call_refused",
            "tool_call_cancelled",
            "context_usage",
            "turn_end",
            "compaction_start",
            "compaction_end",
            "agent_end",
            "run_failed",
        ]
    );
    let terminal: Vec<&str> = events
        .iter()
        .filter(|event| event.is_terminal())
        .map(Event::kind)
        .collect();
    assert_eq!(terminal, ["agent_end", "run_failed"]);
    assert_eq!(
        [
            Termination::Clean,
            Termination::MaxTurns,
            Termination::Cancelled
        ]
        .map(Termination::as_str),
        ["", "max_turns", "cancelled"]
    );
}

#[test]
fn a_reply_runs_its_tool_calls_whatever_stop_reason_it_reports() {
    for stop_reason in [StopReason::ToolUse, StopReason::Stop, StopReason::Length] {
        let assistant = reply(
            stop_reason,
            vec![text("reading"), call_part("call_1", "read")],
        );
        assert_eq!(
            turn_outcome(&assistant, 0),
            Outcome::CalledTools,
            "{stop_reason:?}"
        );
    }
}

#[test]
fn a_reply_without_a_tool_call_ends_the_run_even_one_reporting_tool_use() {
    for stop_reason in [StopReason::ToolUse, StopReason::Stop, StopReason::Length] {
        let assistant = reply(stop_reason, vec![text("done")]);
        assert_eq!(
            turn_outcome(&assistant, 0),
            Outcome::Answered,
            "{stop_reason:?}"
        );
    }
    assert_eq!(
        turn_outcome(&reply(StopReason::Length, Vec::new()), 0),
        Outcome::Answered
    );
}

#[test]
fn the_tool_calls_of_a_failed_or_aborted_reply_never_run() {
    for stop_reason in [StopReason::Error, StopReason::Aborted] {
        let assistant = reply(stop_reason, vec![call_part("call_1", "read")]);
        assert_eq!(
            turn_outcome(&assistant, 0),
            Outcome::Failed,
            "{stop_reason:?}"
        );
    }
}

#[test]
fn a_filtered_reply_ends_the_run_without_running_its_tool_calls() {
    let assistant = reply(StopReason::ContentFilter, vec![call_part("call_1", "read")]);
    assert_eq!(turn_outcome(&assistant, 0), Outcome::Answered);
}

#[test]
fn a_cut_off_tool_call_is_retried_three_times_and_then_the_run_ends() {
    assert_eq!(MAX_CUT_OFF_TOOL_TURNS, 3);
    let cut = reply(StopReason::Length, vec![call_part("call_1", "write")]);
    assert_eq!(turn_outcome(&cut, 0), Outcome::CalledTools);
    assert_eq!(
        turn_outcome(&cut, MAX_CUT_OFF_TOOL_TURNS - 1),
        Outcome::CalledTools
    );
    assert_eq!(
        turn_outcome(&cut, MAX_CUT_OFF_TOOL_TURNS),
        Outcome::Answered
    );
}

#[test]
fn a_complete_tool_call_runs_after_three_cut_off_ones_in_a_row() {
    let complete = reply(StopReason::ToolUse, vec![call_part("call_1", "write")]);
    assert_eq!(
        turn_outcome(&complete, MAX_CUT_OFF_TOOL_TURNS),
        Outcome::CalledTools
    );
}

#[test]
fn classify_sorts_provider_failures_into_four_classes() {
    let cases = [
        ("read error", ErrorClass::Transient),
        (
            "the provider timed out before the first byte",
            ErrorClass::Transient,
        ),
        ("openai request failed: HTTP 503", ErrorClass::Transient),
        ("openai request failed: HTTP 429", ErrorClass::Throttled),
        ("Rate limit reached", ErrorClass::Throttled),
        ("HTTP 400 (prompt is too long)", ErrorClass::ContextOverflow),
        ("HTTP 401 (read error in the prompt)", ErrorClass::Fatal),
        ("provider said no", ErrorClass::Fatal),
        (
            "the input token count (9000) exceeds the maximum; please try again",
            ErrorClass::ContextOverflow,
        ),
        (
            "HTTP 413 status code (no body)",
            ErrorClass::ContextOverflow,
        ),
        (
            "the other side closed the connection",
            ErrorClass::Transient,
        ),
        ("receive failed", ErrorClass::Transient),
        ("too many tokens", ErrorClass::ContextOverflow),
        ("upstream said HTTP 0429", ErrorClass::Throttled),
        ("HTTP ٤٢٩ rate limit reached", ErrorClass::Throttled),
    ];
    for (reason, want) in cases {
        assert_eq!(classify(reason), want, "{reason}");
    }
}

#[test]
fn only_transient_and_throttled_failures_are_retried() {
    assert!(retryable("HTTP 502"));
    assert!(retryable("too many requests"));
    assert!(!retryable("HTTP 400 (prompt is too long)"));
    assert!(!retryable("provider said no"));
}
