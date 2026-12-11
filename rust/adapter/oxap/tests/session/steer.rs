use std::sync::atomic::{AtomicBool, Ordering};

use oxap_protocol::{EnvelopeId, PendingSteer};

use super::*;

fn steer(target: Option<&RunId>) -> MessageSubmitRequest {
    MessageSubmitRequest {
        delivery: RequestedDeliveryMode::STEER,
        target_run_id: target.cloned(),
        ..prompt("change course")
    }
}

fn target_refusal(error: Error) -> &'static str {
    match error {
        Error::InvalidSteerTarget { reason, .. } => reason,
        other => panic!("{other}, want a steer target refusal"),
    }
}

fn guide(session: &dyn Session, target: Option<&RunId>) -> (SubmitRequest, MessageSubmitResponse) {
    let request = SubmitRequest {
        request: steer(target),
        envelope_id: "steer-1".into(),
    };
    let (admitted, mut none) = block_on(session.submit(request.clone())).unwrap();
    assert!(drain(&mut none, WAIT).is_empty(), "a steer opens no stream");
    (request, admitted)
}

fn valid_steered(
    adapter: &Adapter,
    admission: MessageSubmitResponse,
    events: Vec<Envelope>,
    steered: (SubmitRequest, MessageSubmitResponse),
) {
    RunTrace {
        steered: vec![steered],
        ..trace(adapter, prompt("hi"), admission, events)
    }
    .assert_valid();
}

fn of<'a>(events: &'a [Envelope], kind: &str) -> &'a Envelope {
    let found = events
        .iter()
        .find(|event| event.envelope_type.as_str() == kind);
    found.unwrap_or_else(|| panic!("no {kind} in {:?}", kinds(events)))
}

#[test]
fn the_descriptor_that_offers_steering_carries_a_revision_of_its_own() {
    let descriptor = block_on(adapter(config(Vec::new())).probe()).unwrap();
    let steer = descriptor
        .capabilities
        .effective_support("session.message.delivery.steer");
    assert!(steer.is_some(), "steering is not advertised");
    assert_eq!(descriptor.capability_revision, "oxap-agent-rust-v8");
}

#[test]
fn a_steer_joins_the_running_loop_after_its_tool_result_and_the_model_reads_it() {
    let (config, heard) = recorded(vec![calls("{}"), answers("ok")]);
    let (adapter, release) = waiting_tool(config);
    let session = open(&adapter);
    let (admission, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    let run_id = admission.run_id.clone();
    let mut events = until(&mut stream, "action.call.started");

    let guided = guide(session.as_ref(), run_id.as_ref());
    let steered = guided.1.clone();
    assert_eq!(steered.admission, Admission::STEERED);
    assert_eq!(steered.effective_delivery, EffectiveDeliveryMode::STEER);
    assert_eq!(steered.run_id, run_id);
    assert_eq!(steered.target_sequence, events.last().unwrap().sequence);
    let entry = block_on(session.state()).unwrap().active_runs.remove(0);
    let pending = PendingSteer {
        submission_id: steered.submission_id.clone(),
        request_id: "steer-1".into(),
    };
    assert_eq!(entry.pending_steers, [pending]);
    let admitted: Vec<EnvelopeId> = vec!["submit-1".into(), "steer-1".into()];
    assert_eq!(entry.admitted_submit_requests, admitted);

    release.send_timeout((), WAIT).unwrap();
    events.extend(drain(&mut stream, WAIT));
    let order = kinds(&events);
    let applied_at = order.iter().position(|kind| *kind == "run.steer.applied");
    let completed_at = order
        .iter()
        .position(|kind| *kind == "action.call.completed");
    assert!(applied_at > completed_at, "{order:?}");
    let applied = payload(of(&events, "run.steer.applied"));
    assert_eq!(applied["request_id"], "steer-1");
    assert_eq!(applied["boundary"], "tool_result");
    assert_eq!(applied["message_ids"], json!(steered.message_ids));
    assert_eq!(order.last(), Some(&"run.completed"));
    valid_steered(&adapter, admission, events, guided);
    let last = said(&heard.try_iter().last().unwrap());
    assert_eq!(last.last().unwrap(), "user: change course");
}

#[test]
fn a_steer_still_waiting_when_its_run_is_cancelled_is_dropped_before_the_terminal() {
    let (config, heard) = recorded(vec![Turn::Hold(vec![says("hel")]), answers("ok")]);
    let adapter = adapter(config);
    let session = open(&adapter);
    let (admission, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    let mut events = until(&mut stream, "content.delta");
    let guided = guide(session.as_ref(), None);
    cancel(session.as_ref(), admission.run_id.as_ref()).unwrap();
    events.extend(drain(&mut stream, WAIT));
    let order = kinds(&events);
    assert_eq!(
        order[order.len() - 2..],
        ["run.steer.dropped", "run.cancelled"]
    );
    let dropped = payload(of(&events, "run.steer.dropped"));
    assert_eq!(dropped["request_id"], "steer-1");
    assert_eq!(dropped["reason"]["code"], "run_terminated");
    valid_steered(&adapter, admission, events, guided);

    run(&adapter, session.as_ref(), "more", "submit-2");
    let last = said(&heard.try_iter().last().unwrap());
    assert!(
        !last.contains(&"user: change course".to_owned()),
        "{last:?}"
    );
}

#[test]
fn a_steer_with_no_running_loop_to_take_it_names_why() {
    let turns = vec![
        answers("one"),
        calls("{}"),
        answers("two"),
        answers("three"),
    ];
    let (adapter, release) = waiting_tool(config(turns));
    let session = open(&adapter);
    let refusal = |request| submit(session.as_ref(), request, "steer-1").err().unwrap();
    assert_eq!(target_refusal(refusal(steer(None))), "no_active_run");
    let finished = run(&adapter, session.as_ref(), "hi", "submit-1");
    assert_eq!(target_refusal(refusal(steer(None))), "no_active_run");
    assert_eq!(
        target_refusal(refusal(steer(finished[0].run_id.as_ref()))),
        "terminal"
    );
    let unknown = Some(RunId::from("run-unknown"));
    assert_eq!(
        target_refusal(refusal(steer(unknown.as_ref()))),
        "unknown_target"
    );

    let (_, mut running) = submit(session.as_ref(), prompt("busy"), "submit-2").unwrap();
    until(&mut running, "action.call.started");
    let (queued, _) = submit(session.as_ref(), prompt("later"), "submit-3").unwrap();
    assert_eq!(
        target_refusal(refusal(steer(queued.run_id.as_ref()))),
        "queued"
    );
    let choosing = MessageSubmitRequest {
        tool_choice: Some(serde_json::value::to_raw_value(&json!({"allowed": []})).unwrap()),
        ..steer(None)
    };
    match refusal(choosing) {
        Error::UnsupportedControl(control) => {
            assert_eq!(control.feature, "run.tool_selection");
            assert_eq!(control.reason, "unsatisfiable");
        }
        other => panic!("{other}, want an unsatisfiable control"),
    }
    let elsewhere = MessageSubmitRequest {
        model_id: Some("fixture/openai-completions@other".into()),
        ..steer(None)
    };
    let both = MessageSubmitRequest {
        tool_choice: Some(serde_json::value::to_raw_value(&json!({"allowed": []})).unwrap()),
        ..elsewhere.clone()
    };
    for request in [elsewhere, both] {
        match refusal(request) {
            Error::UnsupportedControl(control) => {
                assert_eq!(control.feature, "run.model_selection");
                assert_eq!(control.reason, "unsatisfiable");
            }
            other => panic!("{other}, want an unsatisfiable control"),
        }
    }
    release.send_timeout((), WAIT).unwrap();
}

#[test]
fn a_steer_to_a_run_waiting_on_a_permission_reports_that_it_waits() {
    let (adapter, _heard) = asking(vec![runs_true(), answers("done")]);
    let session = open(&adapter);
    let (admission, mut stream, mut events) = ask(session.as_ref(), "submit-1");
    let requested = events.last().unwrap().clone();
    events.extend(until(&mut stream, "run.status.updated"));
    assert_eq!(
        payload(events.last().unwrap())["status"],
        "waiting_for_input"
    );
    let steered = guide(session.as_ref(), None);
    assert_eq!(steered.1.status, RunStatus::WAITING_FOR_INPUT);
    block_on(session.resolve(answer(&requested, "approve", true))).unwrap();
    events.extend(drain(&mut stream, WAIT));
    let statuses: Vec<_> = events
        .iter()
        .filter(|event| event.envelope_type.as_str() == "run.status.updated")
        .map(|event| payload(event)["status"].clone())
        .collect();
    assert_eq!(statuses, ["waiting_for_input", "running"]);
    RunTrace {
        steered: vec![steered],
        ..trace(&adapter, prompt("build"), admission, events)
    }
    .assert_valid();
}

#[test]
fn a_steer_joins_the_guidance_the_host_configured_and_settles_only_its_own() {
    let (mut config, heard) = recorded(vec![calls("{}"), answers("ok")]);
    let armed = Arc::new(AtomicBool::new(false));
    let host = armed.clone();
    config.steering_messages = Some(Arc::new(move || match host.swap(false, Ordering::SeqCst) {
        true => vec![LoopMessage::User(UserContent::Text("from the host".into()))],
        false => Vec::new(),
    }));
    let (adapter, release) = waiting_tool(config);
    let session = open(&adapter);
    let (admission, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    let mut events = until(&mut stream, "action.call.started");
    let guided = guide(session.as_ref(), None);
    armed.store(true, Ordering::SeqCst);
    release.send_timeout((), WAIT).unwrap();
    events.extend(drain(&mut stream, WAIT));
    let applied: Vec<_> = events
        .iter()
        .filter(|event| event.envelope_type.as_str() == "run.steer.applied")
        .collect();
    assert_eq!(applied.len(), 1, "{:?}", kinds(&events));
    assert_eq!(payload(applied[0])["request_id"], "steer-1");
    valid_steered(&adapter, admission, events, guided);
    let last = said(&heard.try_iter().last().unwrap());
    assert_eq!(
        last[last.len() - 2..],
        ["user: from the host", "user: change course"]
    );
}
