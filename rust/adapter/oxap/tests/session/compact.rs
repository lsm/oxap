use oxap_adapter::CompactRequest;
use oxap_protocol::{
    SessionCompactRequest, SessionCompactResponse, SupportLevel, FEATURE_SESSION_COMPACT,
};

use super::*;

fn compaction(focus: Option<&str>) -> SessionCompactRequest {
    SessionCompactRequest {
        session_id: "session-1".into(),
        focus: focus.map(Into::into),
        ..SessionCompactRequest::default()
    }
}

fn compact(
    session: &dyn Session,
    request: SessionCompactRequest,
) -> Result<(SessionCompactResponse, EventStream), Error> {
    let compactor = session
        .compactor()
        .expect("the session compacts on request");
    block_on(compactor.compact(CompactRequest {
        request,
        envelope_id: "compact-1".into(),
    }))
}

fn refusal(result: Result<(SessionCompactResponse, EventStream), Error>) -> Error {
    match result {
        Err(error) => error,
        Ok((admitted, _)) => panic!("admitted {admitted:?}, want a refusal"),
    }
}

fn valid_compaction(
    adapter: &Adapter,
    asked: &SessionCompactRequest,
    admitted: &SessionCompactResponse,
    events: Vec<Envelope>,
) {
    let admission = MessageSubmitResponse {
        session_id: admitted.session_id.clone(),
        run_id: admitted.run_id.clone(),
        ..MessageSubmitResponse::default()
    };
    let encoded = trace(adapter, prompt("hi"), admission, events).encode();
    let mut lines: Vec<Value> = serde_json::from_slice(&encoded.unwrap()).unwrap();
    for line in &mut lines {
        let (kind, payload) = match line["type"].as_str() {
            Some("session.message.submit.request") => ("session.compact.request", json!(asked)),
            Some("session.message.submit.response") => {
                ("session.compact.response", json!(admitted))
            }
            _ => continue,
        };
        line["type"] = kind.into();
        line["payload"] = payload;
    }
    let lines = serde_json::to_vec(&lines).unwrap();
    let validator = oxap_validation::Validator::new().unwrap();
    let result = validator.validate(&lines, "compaction");
    assert!(result.valid(), "{:?}", result.diagnostics);
}

fn steer_refusal(session: &dyn Session, target: Option<&RunId>) -> &'static str {
    let steer = MessageSubmitRequest {
        delivery: RequestedDeliveryMode::STEER,
        target_run_id: target.cloned(),
        ..prompt("change course")
    };
    match submit(session, steer, "steer-1") {
        Err(Error::InvalidSteerTarget { reason, .. }) => reason,
        Err(other) => panic!("{other}, want a steer refused for its target"),
        Ok(_) => panic!("a compaction run took guidance"),
    }
}

#[test]
fn a_requested_compaction_is_a_run_of_its_own_that_settles_compacted_with_the_summary() {
    let summary = answers("<summary>the session so far</summary>");
    let (config, asked) = recorded(vec![answers("noted"), summary, answers("again")]);
    let adapter = adapter(config);
    let session = open(&adapter);
    let features = block_on(adapter.probe()).unwrap().capabilities.features;
    assert_eq!(
        features[FEATURE_SESSION_COMPACT].level,
        SupportLevel::NATIVE
    );
    run(
        &adapter,
        session.as_ref(),
        "remember the parser",
        "submit-1",
    );

    let request = compaction(Some("the parser"));
    let (admitted, mut stream) = compact(session.as_ref(), request.clone()).unwrap();
    assert_eq!(admitted.admission, Admission::STARTED);
    assert_eq!(admitted.delivery_resolution, "session_idle");
    let events = drain(&mut stream, WAIT);
    assert_eq!(
        kinds(&events),
        [
            "run.started",
            "run.compaction.started",
            "run.compaction.ended",
            "run.completed"
        ]
    );
    assert_eq!(payload(&events[1])["reason"], "requested");
    let ended = payload(&events[2]);
    assert_eq!(ended["outcome"], "completed");
    assert_eq!(ended["summary"]["content"], "the session so far");
    let completed = payload(&events[3]);
    assert_eq!(completed["stop_reason"], "compacted");
    assert_eq!(completed["final_response"]["content"], "the session so far");
    let summarized = said(&asked.try_iter().last().unwrap());
    let instructions = summarized.last().unwrap();
    assert!(
        instructions.ends_with("focus on: the parser"),
        "{instructions}"
    );
    valid_compaction(&adapter, &request, &admitted, events);
    let as_of = block_on(session.state()).unwrap().as_of.unwrap();
    assert_eq!(as_of.admitted_submit_requests, ["submit-1".into()]);

    run(&adapter, session.as_ref(), "and now", "submit-2");
    let next = said(&asked.try_iter().last().unwrap());
    assert!(next[0].starts_with("user: This conversation was compacted."));
    assert_eq!(next.len(), 3, "{next:?}");
}

#[test]
fn a_compaction_is_refused_with_nothing_to_compact_with_steer_delivery_or_continue() {
    let summary = answers("<summary>so far</summary>");
    let adapter = adapter(config(vec![answers("noted"), summary]));
    let session = open(&adapter);
    let empty = refusal(compact(session.as_ref(), compaction(None)));
    assert!(
        matches!(empty, Error::InvalidSubmissionDetail(_)),
        "{empty}"
    );
    run(
        &adapter,
        session.as_ref(),
        "remember the parser",
        "submit-1",
    );

    let steered = SessionCompactRequest {
        delivery: RequestedDeliveryMode::STEER,
        ..compaction(None)
    };
    let steered = refusal(compact(session.as_ref(), steered));
    assert_eq!(refused_feature(steered), "session.message.delivery.steer");
    let continued = SessionCompactRequest {
        continue_after: true,
        ..compaction(None)
    };
    let continued = refusal(compact(session.as_ref(), continued));
    assert_eq!(refused_feature(continued), FEATURE_SESSION_COMPACT);

    let (_, mut stream) = compact(session.as_ref(), compaction(None)).unwrap();
    drain(&mut stream, WAIT);
    let again = refusal(compact(session.as_ref(), compaction(None)));
    assert!(
        matches!(again, Error::InvalidSubmissionDetail(_)),
        "{again}"
    );
}

#[test]
fn a_failed_compaction_fails_its_run_and_keeps_the_history() {
    let refused = Turn::Reply(vec![done(StopReason::Error, "")]);
    let (config, asked) = recorded(vec![answers("noted"), refused, answers("again")]);
    let adapter = adapter(config);
    let session = open(&adapter);
    run(
        &adapter,
        session.as_ref(),
        "remember the parser",
        "submit-1",
    );

    let (admitted, mut stream) = compact(session.as_ref(), compaction(None)).unwrap();
    let events = drain(&mut stream, WAIT);
    assert_eq!(kinds(&events)[2..], ["run.compaction.ended", "run.failed"]);
    assert_eq!(payload(&events[2])["outcome"], "failed");
    let failed = payload(&events[3]);
    assert_eq!(failed["error"]["code"], "compaction_failed");
    assert_eq!(failed["error"]["retriable"], true);
    valid_compaction(&adapter, &compaction(None), &admitted, events);

    run(&adapter, session.as_ref(), "and now", "submit-2");
    let next = said(&asked.try_iter().last().unwrap());
    assert_eq!(next[0], "user: remember the parser");
}

#[test]
fn a_summary_the_provider_aborts_fails_its_run_without_blaming_the_session() {
    let aborted = Turn::Reply(vec![done(StopReason::Aborted, "")]);
    let adapter = adapter(config(vec![answers("noted"), aborted, answers("again")]));
    let session = open(&adapter);
    run(
        &adapter,
        session.as_ref(),
        "remember the parser",
        "submit-1",
    );

    let (admitted, mut stream) = compact(session.as_ref(), compaction(None)).unwrap();
    let events = drain(&mut stream, WAIT);
    assert_eq!(kinds(&events)[2..], ["run.compaction.ended", "run.failed"]);
    let failed = payload(&events[3]);
    assert_eq!(failed["error"]["code"], "compaction_failed");
    assert_eq!(
        failed["error"]["message"],
        "the provider aborted the summary"
    );
    valid_compaction(&adapter, &compaction(None), &admitted, events);
    run(&adapter, session.as_ref(), "and now", "submit-2");
}

#[test]
fn a_compaction_has_no_model_turn_to_steer_and_a_cancel_ends_it_cancelled() {
    let held = Turn::Hold(vec![says("<summary>")]);
    let adapter = adapter(config(vec![answers("noted"), held]));
    let session = open(&adapter);
    run(
        &adapter,
        session.as_ref(),
        "remember the parser",
        "submit-1",
    );

    let (admitted, mut stream) = compact(session.as_ref(), compaction(None)).unwrap();
    let mut events = until(&mut stream, "run.compaction.started");
    let state = block_on(session.state()).unwrap();
    assert!(state.active_runs[0].admitted_submit_requests.is_empty());
    assert!(state.as_of.unwrap().admitted_submit_requests.len() == 1);
    assert_eq!(steer_refusal(session.as_ref(), None), "no_model_turn");
    cancel(session.as_ref(), admitted.run_id.as_ref()).unwrap();
    events.extend(drain(&mut stream, WAIT));
    let order = kinds(&events);
    assert_eq!(
        order[order.len() - 2..],
        ["run.compaction.ended", "run.cancelled"]
    );
    assert_eq!(payload(&events[order.len() - 2])["outcome"], "cancelled");
    valid_compaction(&adapter, &compaction(None), &admitted, events);
}

#[test]
fn a_compaction_running_when_its_session_is_dropped_fails() {
    let held = Turn::Hold(vec![says("<summary>")]);
    let adapter = adapter(config(vec![answers("noted"), held]));
    let session = open(&adapter);
    run(
        &adapter,
        session.as_ref(),
        "remember the parser",
        "submit-1",
    );

    let (admitted, mut stream) = compact(session.as_ref(), compaction(None)).unwrap();
    let mut events = until(&mut stream, "run.compaction.started");
    drop(session);
    events.extend(drain(&mut stream, WAIT));
    let order = kinds(&events);
    assert_eq!(
        order[order.len() - 2..],
        ["run.compaction.ended", "run.failed"]
    );
    let failed = payload(events.last().unwrap());
    assert_eq!(
        failed["error"]["message"],
        "the session was dropped while the run was active"
    );
    valid_compaction(&adapter, &compaction(None), &admitted, events);
}

#[test]
fn a_queued_compaction_refuses_a_steer_naming_it_as_having_no_model_turn() {
    let held = Turn::Hold(vec![says("hel")]);
    let adapter = adapter(config(vec![held]));
    let session = open(&adapter);
    let (running, mut first) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    until(&mut first, "content.delta");
    let (queued, _stream) = compact(session.as_ref(), compaction(None)).unwrap();
    assert_eq!(queued.admission, Admission::QUEUED);
    let target = queued.run_id.as_ref();
    assert_eq!(steer_refusal(session.as_ref(), target), "no_model_turn");
    cancel(session.as_ref(), target).unwrap();
    cancel(session.as_ref(), running.run_id.as_ref()).unwrap();
}

#[test]
fn a_compaction_cancelled_as_it_starts_still_opens_with_its_compaction() {
    for _ in 0..20 {
        let held = Turn::Hold(vec![says("<summary>")]);
        let adapter = adapter(config(vec![answers("noted"), held]));
        let session = open(&adapter);
        run(&adapter, session.as_ref(), "remember", "submit-1");
        let (admitted, mut stream) = compact(session.as_ref(), compaction(None)).unwrap();
        cancel(session.as_ref(), admitted.run_id.as_ref()).unwrap();
        let events = drain(&mut stream, WAIT);
        assert_eq!(
            kinds(&events)[..2],
            ["run.started", "run.compaction.started"]
        );
        assert_eq!(kinds(&events).last(), Some(&"run.cancelled"));
        valid_compaction(&adapter, &compaction(None), &admitted, events);
    }
}
