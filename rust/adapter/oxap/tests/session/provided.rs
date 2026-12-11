use oxap_adapter::CallResolution;
use oxap_protocol::{
    ActionCallResolveRequest, ActionCallResolveResponse, EnvelopeType, InteractionId,
    ProtocolError, ResolveArmStarted, ResolveReason,
};
use oxap_provider::AssistantBlock;
use oxap_validation::Validator;
use serde_json::value::to_raw_value;

use super::*;

fn lookup() -> ToolDefinition {
    ToolDefinition {
        name: "lookup".into(),
        description: "Look a word up.".into(),
        input_schema: Some(to_raw_value(&json!({"type": "object"})).unwrap()),
        execution_owner: "client".into(),
        source: "oxap".into(),
        ..ToolDefinition::default()
    }
}

fn providing(tools: Vec<ToolDefinition>) -> OpenRequest {
    OpenRequest { tools, ..opening() }
}

struct Called {
    adapter: Adapter,
    session: Box<dyn Session>,
    admission: MessageSubmitResponse,
    stream: EventStream,
    events: Vec<Envelope>,
    asked: Value,
    heard: Receiver<Vec<LoopMessage>>,
}

fn called() -> Called {
    let turns = vec![calls_to("lookup", r#"{"word":"oxap"}"#), answers("done")];
    let (config, heard) = recorded(turns);
    let adapter = adapter(config);
    let session = block_on(adapter.open(providing(vec![lookup()]))).expect("the session opens");
    let (admission, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    let events = until(&mut stream, "action.call.requested");
    let asked = payload(events.last().unwrap());
    Called {
        adapter,
        session,
        admission,
        stream,
        events,
        asked,
        heard,
    }
}

fn arm(
    asked: &Value,
    change: impl FnOnce(&mut ActionCallResolveRequest),
) -> ActionCallResolveRequest {
    let text = |field: &str| asked[field].as_str().unwrap().to_owned();
    let mut request = ActionCallResolveRequest {
        interaction_id: text("interaction_id").into(),
        session_id: text("session_id").into(),
        run_id: text("run_id").into(),
        tool_call_id: text("tool_call_id").into(),
        requested_by: text("requested_by").into(),
        responded_by: text("responded_by").into(),
        ..ActionCallResolveRequest::default()
    };
    change(&mut request);
    request
}

fn started(request: &mut ActionCallResolveRequest) {
    request.started = Some(ResolveArmStarted {});
}

fn found(request: &mut ActionCallResolveRequest) {
    request.result = Some(to_raw_value(&json!({"meaning": "oxap"})).unwrap());
}

fn resolve(
    session: &dyn Session,
    id: &str,
    request: ActionCallResolveRequest,
    exchanged: &mut Vec<Envelope>,
) -> ActionCallResolveResponse {
    let resolver = session.call_resolver().expect("the session resolves calls");
    let resolution = CallResolution {
        request_id: id.into(),
        request: request.clone(),
    };
    let answer = block_on(resolver.resolve_call(resolution)).unwrap();
    let kinds = [
        EnvelopeType::ACTION_CALL_RESOLVE_REQUEST,
        EnvelopeType::ACTION_CALL_RESOLVE_RESPONSE,
    ];
    let mut asked = Envelope::new(kinds[0].clone(), id, &request).unwrap();
    let mut told = Envelope::new(kinds[1].clone(), format!("{id}-response"), &answer).unwrap();
    for half in [&mut asked, &mut told] {
        half.session_id = Some("session-1".into());
        half.run_id = Some(request.run_id.clone());
        half.capability_revision = Some(oxap_adapter_oxap::CAPABILITY_REVISION.into());
    }
    told.in_reply_to = Some(asked.id.clone());
    exchanged.extend([asked, told]);
    answer
}

fn validated(called: &Called, events: &[Envelope], exchanged: Vec<Envelope>) {
    let trace = RunTrace {
        opened: Some(providing(vec![lookup()])),
        submitted: Some(prompt("hi")),
        ..RunTrace::new(
            called.admission.clone(),
            block_on(called.adapter.probe()).unwrap(),
            events.to_vec(),
        )
    };
    let mut envelopes: Vec<Envelope> = serde_json::from_slice(&trace.encode().unwrap()).unwrap();
    let requested = envelopes
        .iter()
        .position(|event| event.envelope_type.as_str() == "action.call.requested")
        .unwrap();
    envelopes.splice(requested + 1..requested + 1, exchanged);
    let encoded = serde_json::to_vec(&envelopes).unwrap();
    let result = Validator::new().unwrap().validate(&encoded, "provided");
    assert!(result.valid(), "{:?}", result.diagnostics);
}

#[test]
fn a_provided_tool_is_listed_and_its_call_waits_for_the_opener_whose_result_reaches_the_model() {
    let mut called = called();
    let listed = block_on(
        called
            .session
            .tool_lister()
            .unwrap()
            .tools(Default::default()),
    )
    .unwrap();
    let tool = listed.tools.tools.iter().find(|tool| tool.name == "lookup");
    assert_eq!(tool.unwrap().execution_owner.as_str(), "client");
    assert_eq!(called.asked["execution_owner"], "client");
    assert_eq!(called.asked["responded_by"], "client");
    assert_eq!(called.asked["requested_by"], "oxap.agent");
    let mut exchanged = Vec::new();
    let session = called.session.as_ref();
    let interaction = vec![InteractionId::from(
        called.asked["interaction_id"].as_str().unwrap(),
    )];
    let waiting = block_on(session.state()).unwrap();
    assert_eq!(waiting.status, SessionStatus::WAITING_FOR_INPUT);
    assert_eq!(waiting.active_runs[0].pending_interactions, interaction);
    assert!(waiting.active_runs[0].acknowledged_interactions.is_empty());
    let acknowledged = resolve(
        session,
        "resolve-1",
        arm(&called.asked, started),
        &mut exchanged,
    );
    assert!(acknowledged.accepted, "{acknowledged:?}");
    let working = block_on(session.state()).unwrap();
    assert_eq!(working.active_runs[0].pending_interactions, interaction);
    assert_eq!(
        working.active_runs[0].acknowledged_interactions,
        interaction
    );
    let settled = resolve(
        session,
        "resolve-2",
        arm(&called.asked, found),
        &mut exchanged,
    );
    assert!(settled.accepted, "{settled:?}");
    let mut events = std::mem::take(&mut called.events);
    events.extend(drain(&mut called.stream, WAIT));
    let told = kinds(&events);
    let call = told
        .iter()
        .position(|kind| *kind == "action.call.requested")
        .unwrap();
    let after = &told[call..call + 3];
    assert_eq!(
        after,
        [
            "action.call.requested",
            "action.call.started",
            "action.call.completed"
        ]
    );
    let completed = payload(&events[call + 2]);
    assert_eq!(completed["result"], json!({"meaning": "oxap"}));
    assert_eq!(completed["request_id"], "resolve-2");
    assert_eq!(told.last(), Some(&"run.completed"));
    let second = called.heard.iter().nth(1).unwrap();
    assert_eq!(said(&second).last().unwrap(), r#"tool: {"meaning":"oxap"}"#);
    validated(&called, &events, exchanged);
}

#[test]
fn a_provided_call_the_opener_fails_reaches_the_model_as_the_error_it_stated() {
    let mut called = called();
    let mut exchanged = Vec::new();
    let failing = arm(&called.asked, |request| {
        request.error = Some(ProtocolError {
            code: "not_found".into(),
            message: "no such word".into(),
            ..ProtocolError::default()
        })
    });
    let answer = resolve(
        called.session.as_ref(),
        "resolve-1",
        failing,
        &mut exchanged,
    );
    assert!(answer.accepted, "{answer:?}");
    let mut events = std::mem::take(&mut called.events);
    events.extend(drain(&mut called.stream, WAIT));
    let failed = events
        .iter()
        .find(|event| event.envelope_type.as_str() == "action.call.failed")
        .expect("the call fails");
    assert_eq!(payload(failed)["error"]["code"], "not_found");
    let second = called.heard.iter().nth(1).unwrap();
    assert_eq!(said(&second).last().unwrap(), "tool: no such word");
    validated(&called, &events, exchanged);
}

#[test]
fn a_provided_result_of_content_parts_reaches_the_model_as_its_text_and_image_in_order() {
    let mut called = called();
    let parts = json!([
        {"type": "text", "text": "a picture"},
        {"type": "image", "image": {"data": "iVBORw0KGgo=", "media_type": "image/png"}}
    ]);
    let pictured = |request: &mut ActionCallResolveRequest| {
        request.result = Some(to_raw_value(&parts).unwrap());
    };
    let answer = resolve(
        called.session.as_ref(),
        "resolve-1",
        arm(&called.asked, pictured),
        &mut Vec::new(),
    );
    assert!(answer.accepted, "{answer:?}");
    drain(&mut called.stream, WAIT);
    let second = called.heard.iter().nth(1).unwrap();
    let Some(LoopMessage::ToolResult(result)) = second.last() else {
        panic!("the model was not given the result: {second:?}");
    };
    let [ContentPart::Text(text), ContentPart::Image(image)] = &result.parts[..] else {
        panic!("the result lost its parts: {:?}", result.parts);
    };
    assert_eq!(text.text, "a picture");
    assert_eq!(
        (image.data.as_str(), image.media_type.as_str()),
        ("iVBORw0KGgo=", "image/png")
    );
}

#[test]
fn an_opener_sharing_the_endpoints_id_still_owns_the_tool_it_provides() {
    let turns = vec![calls_to("lookup", "{}"), answers("done")];
    let (config, _heard) = recorded(turns);
    let adapter = adapter(config);
    let mut opened = providing(vec![ToolDefinition {
        execution_owner: "oxap.agent".into(),
        ..lookup()
    }]);
    opened.participant.id = "oxap.agent".into();
    let session = block_on(adapter.open(opened)).unwrap();
    let (_, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    let events = until(&mut stream, "action.call.requested");
    let asked = payload(events.last().unwrap());
    assert_eq!(asked["name"], "lookup");
    assert_eq!(asked["responded_by"], "oxap.agent");
    assert!(asked["interaction_id"].is_string(), "{asked}");
}

#[test]
fn a_provided_call_reusing_an_earlier_calls_id_is_asked_again_rather_than_left_waiting() {
    let turns = vec![
        calls_to("lookup", "{}"),
        calls_to("lookup", "{}"),
        answers("done"),
    ];
    let (config, _heard) = recorded(turns);
    let adapter = adapter(config);
    let session = block_on(adapter.open(providing(vec![lookup()]))).unwrap();
    let (_, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    let mut asked = Vec::new();
    for id in ["resolve-1", "resolve-2"] {
        let events = until(&mut stream, "action.call.requested");
        let call = payload(events.last().unwrap());
        let answer = resolve(session.as_ref(), id, arm(&call, found), &mut Vec::new());
        assert!(answer.accepted, "{answer:?}");
        asked.push(call["interaction_id"].clone());
    }
    assert_ne!(asked[0], asked[1]);
    let told = kinds(&drain(&mut stream, WAIT))
        .last()
        .map(|kind| kind.to_string());
    assert_eq!(told.as_deref(), Some("run.completed"));
}

#[test]
fn a_resolution_of_a_provided_call_is_refused_with_the_highest_reason_it_satisfies() {
    let mut called = called();
    let mut exchanged = Vec::new();
    let session = called.session.as_ref();
    let refusal = |id: &str, request| {
        let answer = resolve(session, id, request, &mut Vec::new());
        assert!(!answer.accepted, "{answer:?}");
        answer
    };
    let unknown = arm(&called.asked, |request| {
        request.interaction_id = "nothing".into()
    });
    let unknown = refusal(
        "resolve-1",
        ActionCallResolveRequest {
            started: Some(ResolveArmStarted {}),
            ..unknown
        },
    );
    assert_eq!(unknown.reason, ResolveReason::UNKNOWN_INTERACTION);
    let stranger = arm(&called.asked, |request| {
        started(request);
        request.responded_by = "someone".into();
    });
    assert_eq!(
        refusal("resolve-2", stranger).reason,
        ResolveReason::WRONG_RESPONDER
    );
    assert!(
        resolve(
            session,
            "resolve-3",
            arm(&called.asked, started),
            &mut exchanged
        )
        .accepted
    );
    let again = refusal("resolve-4", arm(&called.asked, started));
    assert_eq!(again.reason, ResolveReason::REPEATED_ACKNOWLEDGEMENT);
    assert!(
        resolve(
            session,
            "resolve-5",
            arm(&called.asked, found),
            &mut exchanged
        )
        .accepted
    );
    let late = refusal("resolve-6", arm(&called.asked, found));
    assert_eq!(late.reason, ResolveReason::ALREADY_RESOLVED);
    let mut events = std::mem::take(&mut called.events);
    events.extend(drain(&mut called.stream, WAIT));
    let completed = events
        .iter()
        .find(|event| event.envelope_type.as_str() == "action.call.completed")
        .unwrap();
    let cited = late.details.and_then(|details| details.settlement_id);
    assert_eq!(cited, Some(completed.id.clone()));
    validated(&called, &events, exchanged);
}

#[test]
fn cancelling_a_run_closes_its_pending_provided_call_before_the_terminal() {
    let mut called = called();
    let status = cancel(called.session.as_ref(), called.admission.run_id.as_ref());
    assert_eq!(status, Ok(RunStatus::CANCELLING));
    called.events.extend(drain(&mut called.stream, WAIT));
    let told = kinds(&called.events);
    let tail = &told[told.len() - 2..];
    assert_eq!(tail, ["action.call.cancelled", "run.cancelled"]);
    let late = resolve(
        called.session.as_ref(),
        "resolve-1",
        arm(&called.asked, found),
        &mut Vec::new(),
    );
    assert_eq!(late.reason, ResolveReason::ALREADY_RESOLVED);
    trace(
        &called.adapter,
        prompt("hi"),
        called.admission.clone(),
        called.events.clone(),
    )
    .assert_valid();
}

#[test]
fn a_provided_call_cut_off_at_the_output_limit_reports_no_call_and_never_reaches_the_opener() {
    let call = ToolCall {
        id: "call-1".into(),
        name: "lookup".into(),
        arguments: "{".into(),
        thought_signature: None,
    };
    let cut_off = message(StopReason::Length, vec![AssistantBlock::ToolCall(call)]);
    let turns = vec![
        Turn::Reply(vec![Event::Done { message: cut_off }]),
        answers("done"),
    ];
    let (config, heard) = recorded(turns);
    let adapter = adapter(config);
    let session = block_on(adapter.open(providing(vec![lookup()]))).unwrap();
    let (admission, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    let events = drain(&mut stream, WAIT);
    let told = kinds(&events);
    assert!(
        !told.iter().any(|kind| kind.starts_with("action.call.")),
        "{told:?}"
    );
    assert_eq!(told.last(), Some(&"run.completed"));
    let second = heard.iter().nth(1).unwrap();
    assert!(said(&second).last().unwrap().contains("output token limit"));
    trace(&adapter, prompt("hi"), admission, events).assert_valid();
}

#[test]
fn an_open_refuses_a_provided_tool_it_cannot_carry_naming_the_tool() {
    let adapter = adapter(config(vec![]));
    let stranger = ToolDefinition {
        execution_owner: "someone".into(),
        ..lookup()
    };
    let elsewhere = ToolDefinition {
        source: "elsewhere".into(),
        ..lookup()
    };
    let asks = ToolDefinition {
        name: "request_user_input".into(),
        ..lookup()
    };
    let nameless = ToolDefinition {
        name: String::new(),
        ..lookup()
    };
    let spaced = ToolDefinition {
        name: "look up".into(),
        ..lookup()
    };
    let long_name = "l".repeat(65);
    let long = ToolDefinition {
        name: long_name.clone(),
        ..lookup()
    };
    let draft7 = ToolDefinition {
        input_schema: Some(
            to_raw_value(&json!({"$schema": "http://json-schema.org/draft-07/schema#"})).unwrap(),
        ),
        ..lookup()
    };
    let many = (0..65)
        .map(|index| ToolDefinition {
            name: format!("tool_{index}"),
            ..lookup()
        })
        .collect();
    let requests = [
        ("", vec![nameless]),
        ("lookup", vec![stranger]),
        ("lookup", vec![elsewhere]),
        ("request_user_input", vec![asks]),
        ("lookup", vec![lookup(), lookup()]),
        ("look up", vec![spaced]),
        (long_name.as_str(), vec![long]),
        ("lookup", vec![draft7]),
        ("tool_64", many),
    ];
    for (name, tools) in requests {
        match block_on(adapter.open(providing(tools))) {
            Err(Error::UnsupportedControl(control)) => {
                assert_eq!(control.feature, "action.tools.provide");
                assert_eq!(control.reason, "unsatisfiable");
                assert_eq!(control.tool, name);
            }
            other => panic!("{:?}, want a refusal naming {name}", other.err()),
        }
    }
}

#[test]
fn an_open_discloses_its_provided_tool_limits_and_admits_up_to_them() {
    let adapter = adapter(config(vec![]));
    let descriptor = block_on(adapter.probe()).unwrap();
    let provide = &descriptor.capabilities.features["action.tools.provide"];
    assert_eq!(provide.max_tools(), Some(64));
    assert_eq!(
        provide.name_pattern().as_deref(),
        Some("^[a-zA-Z0-9_-]{1,64}$")
    );
    assert_eq!(
        provide.schema_dialect().as_deref(),
        Some("https://json-schema.org/draft/2020-12/schema")
    );
    let dialects = [
        json!({"$schema": "https://json-schema.org/draft/2020-12/schema"}),
        json!({"$schema": ""}),
        json!({"$schema": null}),
        json!({"type": "object"}),
        Value::Null,
    ];
    let mut tools: Vec<ToolDefinition> = (0..64)
        .map(|index| ToolDefinition {
            name: format!("Tool-{index}_{}", "x".repeat(50)),
            input_schema: dialects
                .get(index)
                .map(|schema| to_raw_value(schema).unwrap()),
            ..lookup()
        })
        .collect();
    tools[63].input_schema = None;
    block_on(adapter.open(providing(tools))).expect("64 tools within the limits open");
}
