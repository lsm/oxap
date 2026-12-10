use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{unbounded, Receiver};
use oxap_adapter::runtime::Runtime;
use oxap_adapter::testkit::RunTrace;
use oxap_adapter::{Descriptor, OpenRequest};
use oxap_adapter_oxap::{RunEvents, CAPABILITY_REVISION, ENDPOINT_ID, NATIVE_SOURCE};
use oxap_agent::{Cancel, Config, Event as LoopEvent, Run, Streamer, TurnRequest};
use oxap_protocol::{
    Admission, CapabilityDescriptor, EffectiveDeliveryMode, EndpointDescriptor, Envelope,
    FeatureSupport, MessageSubmitResponse, Participant, RequestedDeliveryMode, RunStatus,
    SupportLevel, ToolSourceDescriptor, PROFILE, VERSION,
};
use oxap_provider::{
    AssistantBlock, AssistantMessage, ContentPart, Event, ImagePart, Message, Model, StopReason,
    StreamOptions, TextPart, ToolCall, ToolResult, Usage, UserContent,
};
use serde_json::{json, Value};

const MODEL: &str = "local/openai-completions@m";

enum Turn {
    Reply(Vec<Event>),
    Hold(Vec<Event>),
}

struct Scripted(Mutex<std::vec::IntoIter<Turn>>);

impl Streamer for Scripted {
    fn stream(&self, _: TurnRequest, done: Receiver<()>) -> Receiver<Event> {
        let turn = self.0.lock().unwrap().next().expect("a scripted turn");
        let (out, events) = unbounded();
        thread::spawn(move || {
            let (sent, hold) = match turn {
                Turn::Reply(sent) => (sent, false),
                Turn::Hold(sent) => (sent, true),
            };
            for event in sent {
                out.send(event).unwrap();
            }
            if hold {
                let _ended = done.recv();
            }
        });
        events
    }
}

fn message(stop_reason: StopReason, content: Vec<AssistantBlock>) -> AssistantMessage {
    AssistantMessage {
        content,
        api: "openai-completions".into(),
        provider: "local".into(),
        model: "m".into(),
        usage: Usage {
            input_tokens: 5,
            output_tokens: 2,
            cache_read_tokens: 3,
            ..Usage::default()
        },
        stop_reason,
        timestamp: 0,
    }
}

fn says(text: &str) -> Event {
    Event::TextDelta {
        content_index: 0,
        delta: text.into(),
        partial: message(StopReason::Stop, Vec::new()),
    }
}

fn thinks(text: &str) -> Event {
    Event::ThinkingDelta {
        content_index: 0,
        delta: text.into(),
        partial: message(StopReason::Stop, Vec::new()),
    }
}

fn done(stop_reason: StopReason, text: &str) -> Event {
    let block = AssistantBlock::Text(TextPart { text: text.into() });
    Event::Done {
        message: message(stop_reason, vec![block]),
    }
}

fn calls(arguments: &str) -> Turn {
    let call = ToolCall {
        id: "call-1".into(),
        name: "Read".into(),
        arguments: arguments.into(),
        thought_signature: None,
    };
    let message = message(StopReason::ToolUse, vec![AssistantBlock::ToolCall(call)]);
    Turn::Reply(vec![Event::Done { message }])
}

fn answers(text: &str) -> Turn {
    Turn::Reply(vec![says(text), done(StopReason::Stop, text)])
}

fn text_part(text: &str) -> ContentPart {
    ContentPart::Text(TextPart { text: text.into() })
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

fn config(turns: Vec<Turn>) -> Config {
    Config {
        model: Model {
            id: "m".into(),
            api: "openai-completions".into(),
            provider: "local".into(),
            ..Model::default()
        },
        system_prompt: None,
        streamer: std::sync::Arc::new(Scripted(Mutex::new(turns.into_iter()))),
        options: StreamOptions::default(),
        tools: Vec::new(),
        compact_tool_output: false,
        max_iterations: 0,
        retry_delay: Duration::from_millis(1),
        max_retry_delay: Duration::from_millis(1),
        first_byte_timeout: Duration::ZERO,
        idle_timeout: Duration::ZERO,
        compactor: None,
        gate: None,
        steering_messages: None,
        follow_up_messages: None,
        prompts_are_steering: false,
        notice: None,
        transform_context: None,
        convert_to_llm: None,
        next_model: None,
        tool_output_middleware: None,
        rewrite_tool_args: None,
        raise_max_tokens_on_cut_off: false,
        api_key: None,
        get_api_key: None,
        session_id: None,
        thinking_budgets: None,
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
    let prompt = Message::User(UserContent::Text("hi".into()));
    let run = Run::start(Cancel::new(), config(turns), vec![prompt]);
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
    assert_eq!(
        completed.extensions["oxap"].get(),
        r#"{"result_text":"contents"}"#
    );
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
