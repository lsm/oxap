#![cfg(unix)]

mod support;

use oxap_adapter::runtime::Runtime;
use oxap_adapter::testkit::RunTrace;
use oxap_adapter::{Descriptor, OpenRequest};
use oxap_adapter_oxap::{RunEvents, CAPABILITY_REVISION, ENDPOINT_ID, NATIVE_SOURCE};
use oxap_agent::{Cancel, Config, Event as LoopEvent, Run, SKIPPED_FOR_STEERING};
use oxap_protocol::{
    Admission, CapabilityDescriptor, EffectiveDeliveryMode, EndpointDescriptor, Envelope,
    FeatureSupport, MessageSubmitResponse, Participant, RequestedDeliveryMode, RunStatus,
    SupportLevel, ToolSourceDescriptor, PROFILE, VERSION,
};
use oxap_provider::{
    ArtifactReference, AssistantBlock, ContentPart, Event, ImagePart, Message, StopReason,
    ToolCall, ToolResult, UserContent,
};
use serde_json::{json, Value};
use support::*;

fn thinks(text: &str) -> Event {
    Event::ThinkingDelta {
        content_index: 0,
        delta: text.into(),
        partial: message(StopReason::Stop, Vec::new()),
    }
}

struct Outcome {
    trace: RunTrace,
    events: Vec<Envelope>,
}

impl Outcome {
    fn kinds(&self) -> Vec<&str> {
        self.events
            .iter()
            .map(|event| event.envelope_type.as_str())
            .collect()
    }

    fn payload(&self, kind: &str) -> Value {
        let event = self.event(kind);
        serde_json::from_str(event.payload.as_ref().unwrap().get()).unwrap()
    }

    fn event(&self, kind: &str) -> &Envelope {
        let found = self
            .events
            .iter()
            .rfind(|event| event.envelope_type.as_str() == kind);
        found.unwrap_or_else(|| panic!("no {kind} in {:?}", self.kinds()))
    }
}

fn descriptor() -> Descriptor {
    let features = [
        "protocol.initialize",
        "capabilities",
        "session.open",
        "session.message.submit",
        "run.streaming",
        "content.reasoning",
        "content.image",
        "action.tools",
        "action.tools.execute",
        "run.cancel",
        "run.status",
    ]
    .map(|key| {
        let support = FeatureSupport {
            level: SupportLevel::NATIVE,
            ..FeatureSupport::default()
        };
        (key.to_owned(), support)
    });
    Descriptor {
        capabilities: CapabilityDescriptor {
            endpoint: EndpointDescriptor {
                id: ENDPOINT_ID.into(),
                name: "oxap agent loop".into(),
                version: VERSION.into(),
                adapter: "in-process".into(),
            },
            protocol_versions: vec![VERSION.into()],
            profiles: vec![PROFILE.into()],
            features: features.into(),
            sources: vec![ToolSourceDescriptor {
                id: NATIVE_SOURCE.into(),
                kind: "native".into(),
                ..ToolSourceDescriptor::default()
            }],
            ..CapabilityDescriptor::default()
        },
        capability_revision: CAPABILITY_REVISION.into(),
        ..Descriptor::default()
    }
}

fn project(turns: Vec<Turn>, act: impl Fn(&Run, &LoopEvent)) -> Outcome {
    project_seeing(turns, |_| true, act)
}

fn project_seeing(
    turns: Vec<Turn>,
    seen: impl Fn(&LoopEvent) -> bool,
    act: impl Fn(&Run, &LoopEvent),
) -> Outcome {
    project_configured(config(turns), seen, act)
}

fn project_configured(
    config: Config,
    seen: impl Fn(&LoopEvent) -> bool,
    act: impl Fn(&Run, &LoopEvent),
) -> Outcome {
    let prompt = Message::User(UserContent::Text("hi".into()));
    let run = Run::start(Cancel::new(), config, vec![prompt]);
    let mut projection = RunEvents::new(
        Runtime::default(),
        "session-1".into(),
        "run-1".into(),
        MODEL.into(),
    );
    let mut events = vec![projection.started()];
    for event in run.events() {
        act(&run, &event);
        if seen(&event) {
            events.extend(projection.project(event));
        }
    }
    let admission = MessageSubmitResponse {
        session_id: "session-1".into(),
        accepted: true,
        submission_id: "submission-1".into(),
        requested_delivery: RequestedDeliveryMode::AUTO,
        effective_delivery: EffectiveDeliveryMode::START,
        delivery_resolution: "session_idle".into(),
        admission: Admission::STARTED,
        run_id: Some("run-1".into()),
        status: RunStatus::RUNNING,
        model_id: MODEL.into(),
        ..MessageSubmitResponse::default()
    };
    let cancelled = events.last().unwrap().envelope_type.as_str() == "run.cancelled";
    let trace = RunTrace {
        opened: Some(OpenRequest {
            participant: Participant {
                id: "client".into(),
                ..Participant::default()
            },
            ..OpenRequest::default()
        }),
        cancelled,
        ..RunTrace::new(admission, descriptor(), events.clone())
    };
    trace.assert_valid();
    Outcome { trace, events }
}

fn resolving(result: ToolResult) -> impl Fn(&Run, &LoopEvent) {
    move |run, event| {
        if let LoopEvent::ToolCallRequested(call) = event {
            run.resolve_tool(&call.id, result.clone()).unwrap();
        }
    }
}

#[test]
fn a_reply_streams_its_parts_under_one_message_and_completes_the_run() {
    let turn = Turn::Reply(vec![
        thinks("hmm"),
        says("hel"),
        says(""),
        says("lo"),
        done(StopReason::Length, "hello"),
    ]);
    let run = project(vec![turn], |_, _| {});
    assert_eq!(
        run.kinds(),
        [
            "run.started",
            "content.delta",
            "content.delta",
            "content.delta",
            "content.completed",
            "run.completed",
        ]
    );
    assert_eq!(run.payload("run.started")["model_id"], MODEL);
    let part = |index: usize| -> Value {
        let payload = run.events[index].payload.as_ref().unwrap();
        serde_json::from_str(payload.get()).unwrap()
    };
    assert_eq!(
        [1, 2, 3].map(|index| part(index)["part"].clone()),
        [
            json!({"type": "reasoning", "reasoning": "hmm"}),
            json!({"type": "text", "text": "hel"}),
            json!({"type": "text", "text": "lo"}),
        ]
    );
    let usage = json!({
        "input_tokens": 5,
        "cache_read_input_tokens": 3,
        "output_tokens": 2,
        "total_tokens": 10,
    });
    let closed = run.payload("content.completed");
    assert_eq!(closed["usage"], usage);
    for index in [1, 2, 3] {
        assert_eq!(part(index)["message_id"], closed["message_id"]);
    }
    let completed = run.payload("run.completed");
    assert_eq!(completed["final_response"]["content"], "hello");
    assert_eq!(completed["stop_reason"], "max_tokens");
    assert_eq!(completed["model_id"], MODEL);
    assert_eq!(completed["usage"], usage);
}

#[test]
fn a_tool_call_is_reported_after_its_reply_and_the_run_sums_both_replies() {
    let result = ToolResult {
        parts: vec![text_part("contents")],
        details: Some(json!({"bytes": 8})),
        ..ToolResult::default()
    };
    let turns = vec![calls("{\n  \"path\": \"a\"\r\n}"), answers("done")];
    let run = project(turns, resolving(result));
    assert_eq!(
        run.kinds(),
        [
            "run.started",
            "content.completed",
            "action.call.requested",
            "action.call.started",
            "action.call.completed",
            "content.delta",
            "content.completed",
            "run.completed",
        ]
    );
    let requested = run.payload("action.call.requested");
    assert_eq!(requested["arguments_json"], json!({"path": "a"}));
    assert_eq!(requested["requested_by"], ENDPOINT_ID);
    assert_eq!(requested["execution_owner"], ENDPOINT_ID);
    assert_eq!(requested["source"], NATIVE_SOURCE);
    let trace = run.trace.encode().unwrap();
    assert!(
        !trace.contains(&b'\n') && !trace.contains(&b'\r'),
        "an event must stay on one line"
    );
    let completed = run.event("action.call.completed");
    assert_eq!(completed.tool_call_id, Some("call-1".into()));
    let ours: Value = serde_json::from_str(completed.extensions["oxap"].get()).unwrap();
    assert_eq!(ours["result_text"], "contents");
    assert_eq!(
        run.payload("action.call.completed")["result"],
        json!({"bytes": 8})
    );
    assert_eq!(
        run.payload("content.completed")["usage"]["total_tokens"],
        10
    );
    assert_eq!(run.payload("run.completed")["usage"]["total_tokens"], 20);
}

#[test]
fn an_image_result_is_carried_as_content_parts() {
    let image = ContentPart::Image(ImagePart {
        data: "aGk=".into(),
        media_type: "image/png".into(),
    });
    let result = ToolResult {
        parts: vec![text_part("a picture"), image],
        ..ToolResult::default()
    };
    let run = project(vec![calls("{}"), answers("done")], resolving(result));
    assert_eq!(
        run.payload("action.call.completed")["result"],
        json!([
            {"type": "text", "text": "a picture"},
            {"type": "image", "image": {"data": "aGk=", "media_type": "image/png"}},
        ])
    );
}

#[test]
fn a_failed_tool_reports_its_text_and_details_and_the_run_goes_on() {
    let result = ToolResult {
        parts: vec![text_part("no such file")],
        is_error: true,
        details: Some(json!({"path": "a"})),
        ..ToolResult::default()
    };
    let run = project(vec![calls("not json"), answers("sorry")], resolving(result));
    assert_eq!(
        run.payload("action.call.requested")["arguments_json"],
        "not json"
    );
    assert_eq!(
        run.payload("action.call.failed")["error"],
        json!({"code": "tool_failed", "message": "no such file", "details": {"path": "a"}})
    );
    assert_eq!(
        run.payload("run.completed")["final_response"]["content"],
        "sorry"
    );
}

#[test]
fn a_provider_refusal_or_an_unfinished_stream_fails_the_run_with_its_reason() {
    let refusal = Event::Error {
        reason: "provider said no".into(),
    };
    let unfinished = "the provider stream closed without a terminal event";
    for (turn, reason) in [(vec![refusal], "provider said no"), (vec![], unfinished)] {
        let run = project(vec![Turn::Reply(turn)], |_, _| {});
        assert_eq!(run.kinds(), ["run.started", "run.failed"]);
        assert_eq!(
            run.payload("run.failed")["error"],
            json!({"code": "provider_error", "message": reason, "retriable": false})
        );
    }
}

#[test]
fn a_run_that_fails_after_a_tool_call_still_reports_the_tokens_it_spent() {
    let refusal = Event::Error {
        reason: "provider said no".into(),
    };
    let turns = vec![calls("{}"), Turn::Reply(vec![refusal])];
    let run = project(turns, resolving(ToolResult::default()));
    assert_eq!(run.payload("run.failed")["usage"]["total_tokens"], 10);
}

#[test]
fn cancelling_mid_reply_or_mid_call_settles_the_run_cancelled() {
    let mid_reply = project(vec![Turn::Hold(vec![says("hel")])], |run, event| {
        if matches!(event, LoopEvent::TextDelta(_)) {
            run.cancel();
        }
    });
    assert_eq!(
        mid_reply.kinds(),
        ["run.started", "content.delta", "run.cancelled"]
    );
    let mid_call = project(vec![calls("{}")], |run, event| {
        if matches!(event, LoopEvent::ToolCallRequested(_)) {
            run.cancel();
        }
    });
    assert_eq!(
        mid_call.kinds()[2..],
        [
            "action.call.requested",
            "action.call.started",
            "action.call.cancelled",
            "run.cancelled",
        ]
    );
    let cancelled = mid_call.payload("run.cancelled");
    assert_eq!(cancelled["reason"], "cancel confirmed");
    assert_eq!(cancelled["usage"]["total_tokens"], 10);
}

#[test]
fn a_call_whose_request_was_never_seen_has_no_events_however_it_ends() {
    let unrequested = |event: &LoopEvent| !matches!(event, LoopEvent::ToolCallRequested(_));
    let resolved = project_seeing(
        vec![calls("{}"), answers("done")],
        unrequested,
        resolving(ToolResult::default()),
    );
    assert_eq!(
        resolved.kinds(),
        [
            "run.started",
            "content.completed",
            "content.delta",
            "content.completed",
            "run.completed",
        ]
    );
    let cancelled = project_seeing(vec![calls("{}")], unrequested, |run, event| {
        if matches!(event, LoopEvent::ToolCallRequested(_)) {
            run.cancel();
        }
    });
    assert_eq!(
        cancelled.kinds(),
        ["run.started", "content.completed", "run.cancelled"]
    );
}

#[test]
fn an_unrequested_call_after_a_reported_one_stays_unreported() {
    let requests = std::cell::Cell::new(0);
    let first_request_only = |event: &LoopEvent| {
        let request = matches!(event, LoopEvent::ToolCallRequested(_));
        requests.set(requests.get() + usize::from(request));
        !request || requests.get() == 1
    };
    let run = project_seeing(
        vec![calls("{}"), calls("{}"), answers("done")],
        first_request_only,
        resolving(ToolResult::default()),
    );
    let reported = run
        .kinds()
        .into_iter()
        .filter(|kind| kind.starts_with("action."))
        .collect::<Vec<_>>();
    assert_eq!(
        reported,
        [
            "action.call.requested",
            "action.call.started",
            "action.call.completed",
        ]
    );
}

#[test]
fn a_call_whose_end_was_never_seen_is_cancelled_before_the_run_ends() {
    let unended = |event: &LoopEvent| {
        !matches!(
            event,
            LoopEvent::ToolCallResolved { .. } | LoopEvent::ToolCallCancelled { .. }
        )
    };
    let cancelled = project_seeing(vec![calls("{}")], unended, |run, event| {
        if matches!(event, LoopEvent::ToolCallRequested(_)) {
            run.cancel();
        }
    });
    assert_eq!(
        cancelled.kinds()[3..],
        [
            "action.call.started",
            "action.call.cancelled",
            "run.cancelled"
        ]
    );
    let closed = Turn::Reply(Vec::new());
    let failed = project_seeing(
        vec![calls("{}"), closed],
        unended,
        resolving(ToolResult::default()),
    );
    assert_eq!(
        failed.kinds()[3..],
        ["action.call.started", "action.call.cancelled", "run.failed"]
    );
}

#[test]
fn arguments_that_are_not_one_valid_document_are_reported_as_their_exact_text() {
    for arguments in [
        "{\"path\": \"a\nb\"}",
        "{\"path\": \"a\rb\"}",
        r#"{"path": "a", "path": "b"}"#,
        r#"{"path": "a"} {}"#,
    ] {
        let run = project(
            vec![calls(arguments), answers("done")],
            resolving(ToolResult::default()),
        );
        assert_eq!(
            run.payload("action.call.requested")["arguments_json"],
            arguments
        );
    }
}

fn replies_with(stop_reason: StopReason, calls: &[(&str, &str)]) -> Turn {
    let blocks = calls.iter().map(|(id, name)| {
        AssistantBlock::ToolCall(ToolCall {
            id: (*id).into(),
            name: (*name).into(),
            arguments: "{}".into(),
            thought_signature: None,
        })
    });
    let message = message(stop_reason, blocks.collect());
    Turn::Reply(vec![Event::Done { message }])
}

fn failures(run: &Outcome) -> Vec<(Option<String>, String)> {
    let failed = run
        .events
        .iter()
        .filter(|event| event.envelope_type.as_str() == "action.call.failed");
    failed
        .map(|event| {
            let payload: Value =
                serde_json::from_str(event.payload.as_ref().unwrap().get()).unwrap();
            let id = event.tool_call_id.as_ref().map(|id| id.as_str().to_owned());
            (id, payload["error"]["message"].as_str().unwrap().to_owned())
        })
        .collect()
}

#[test]
fn a_call_the_loop_refuses_itself_is_reported_as_a_failed_call_with_its_reason() {
    let cut_off = project(
        vec![
            replies_with(StopReason::Length, &[("call-1", "Read")]),
            answers("done"),
        ],
        |_, _| {},
    );
    let [(id, message)] = &failures(&cut_off)[..] else {
        panic!("one failed call in {:?}", cut_off.kinds());
    };
    assert_eq!(id.as_deref(), Some("call-1"));
    assert!(message.contains("output token limit"), "{message}");
    assert_eq!(
        cut_off.payload("action.call.failed")["error"]["code"],
        "tool_failed"
    );

    let unnamed = project(
        vec![
            replies_with(StopReason::ToolUse, &[("", "Read"), ("call-2", "")]),
            answers("done"),
        ],
        |_, _| {},
    );
    let [(id, message)] = &failures(&unnamed)[..] else {
        panic!("one failed call in {:?}", unnamed.kinds());
    };
    assert!(id.as_deref().is_some_and(|id| !id.is_empty()));
    assert!(message.contains("no id"), "{message}");
}

#[test]
fn a_call_skipped_for_steering_is_reported_as_a_failed_call() {
    let mut steered = config(vec![
        replies_with(
            StopReason::ToolUse,
            &[("call-1", "Read"), ("call-2", "Read")],
        ),
        answers("done"),
    ]);
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let queued = armed.clone();
    steered.steering_messages = Some(std::sync::Arc::new(move || {
        match queued.swap(false, std::sync::atomic::Ordering::SeqCst) {
            true => vec![Message::User(UserContent::Text("stop".into()))],
            false => Vec::new(),
        }
    }));
    let resolve = resolving(ToolResult::default());
    let run = project_configured(
        steered,
        |_| true,
        |run, event| {
            if matches!(event, LoopEvent::ToolCallRequested(_)) {
                armed.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            resolve(run, event);
        },
    );
    assert_eq!(
        failures(&run),
        [(Some("call-2".to_owned()), SKIPPED_FOR_STEERING.to_owned())]
    );
}

#[test]
fn a_call_reports_its_result_sizes_and_the_terminal_reports_the_context_it_used() {
    let result = ToolResult {
        parts: vec![text_part("contents")],
        details: Some(json!({"bytes": 8})),
        artifacts: vec![ArtifactReference {
            artifact_id: "artifact-1".into(),
            uri: Some("artifact://artifact-1".into()),
            ..ArtifactReference::default()
        }],
        ..ToolResult::default()
    };
    let mut shortened = config(vec![calls(r#"{"path":"a"}"#), answers("done")]);
    shortened.tool_output_middleware = Some(std::sync::Arc::new(|_, result| {
        result.parts = vec![text_part("c")];
    }));
    let run = project_configured(shortened, |_| true, resolving(result));
    let ours: Value =
        serde_json::from_str(run.event("action.call.completed").extensions["oxap"].get()).unwrap();
    assert_eq!(
        ours,
        json!({
            "result_text": "c",
            "tool_usage": {
                "raw_bytes": 31,
                "returned_bytes": 24,
                "estimated_tokens": 7,
                "artifacts": 1,
                "artifact_refs": "artifact://artifact-1",
            },
        })
    );
    let settled: Value =
        serde_json::from_str(run.event("run.completed").extensions["oxap"].get()).unwrap();
    assert_eq!(settled, json!({"context_tokens": 79}));
}

#[test]
fn a_compaction_end_whose_start_was_never_seen_has_no_event() {
    let mut projection = RunEvents::new(
        Runtime::default(),
        "session-1".into(),
        "run-1".into(),
        "model".into(),
    );
    let ended = LoopEvent::CompactionEnd(oxap_agent::Compaction::Cancelled);
    assert!(projection.project(ended).is_empty());
}
