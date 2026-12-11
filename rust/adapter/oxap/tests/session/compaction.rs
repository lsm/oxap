use oxap_protocol::{
    CompactionKind, CompactionPolicy, SessionSettingsUpdateRequest, SupportLevel,
    FEATURE_COMPACTION_POLICY, FEATURE_RUN_COMPACTION, MODE_SESSION_LIVE, MODE_SESSION_OPEN,
};
use oxap_provider::Model;

use super::*;

fn policy(kind: CompactionKind, share_percent: i64, tokens: i64) -> CompactionPolicy {
    CompactionPolicy {
        kind,
        share_percent,
        tokens,
    }
}

fn opened_with(adapter: &Adapter, policy: CompactionPolicy) -> Result<Box<dyn Session>, Error> {
    block_on(adapter.open(OpenRequest {
        compaction_policy: Some(policy),
        ..opening()
    }))
}

fn windowed(turns: Vec<Turn>, context_window: u32) -> Config {
    let base = config(turns);
    Config {
        model: Model {
            context_window,
            ..base.model.clone()
        },
        ..base
    }
}

fn at(events: &[Envelope], kind: &str) -> usize {
    let found = kinds(events).iter().position(|name| *name == kind);
    found.unwrap_or_else(|| panic!("no {kind} in {:?}", kinds(events)))
}

#[test]
fn automatic_compaction_and_its_policy_are_advertised() {
    let descriptor = block_on(adapter(config(Vec::new())).probe()).unwrap();
    let features = &descriptor.capabilities.features;
    assert_eq!(features[FEATURE_RUN_COMPACTION].level, SupportLevel::NATIVE);
    let policy = &features[FEATURE_COMPACTION_POLICY];
    assert_eq!(policy.level, SupportLevel::NATIVE);
    assert_eq!(policy.modes, [MODE_SESSION_OPEN, MODE_SESSION_LIVE]);
}

#[test]
fn a_token_threshold_set_live_compacts_the_next_run_between_its_turns() {
    let summary = answers("<analysis>notes</analysis><summary>the session so far</summary>");
    let turns = vec![calls("{}"), summary, answers("done"), answers("again")];
    let (config, asked) = recorded(turns);
    let adapter = adapter(config);
    let session = open(&adapter);
    let updater = session.settings_updater().unwrap();
    let (response, state) = block_on(updater.update_settings(SessionSettingsUpdateRequest {
        session_id: "session-1".into(),
        compaction_policy: Some(policy(CompactionKind::TOKENS, 0, 1)),
        ..SessionSettingsUpdateRequest::default()
    }))
    .unwrap();
    assert_eq!(response.previous_compaction_policy, None);
    assert_eq!(response.compaction_policy, state.compaction_policy);
    assert_eq!(
        state.compaction_policy,
        Some(policy(CompactionKind::TOKENS, 0, 1))
    );

    let events = run(&adapter, session.as_ref(), "use the tool", "submit-1");
    let started = at(&events, "run.compaction.started");
    assert!(started > at(&events, "action.call.completed"));
    assert_eq!(kinds(&events)[started + 1], "run.compaction.ended");
    assert_eq!(kinds(&events).last(), Some(&"run.completed"));
    assert_eq!(payload(&events[started])["reason"], "threshold");
    let ended = payload(&events[started + 1]);
    assert_eq!(
        ended["compaction_id"],
        payload(&events[started])["compaction_id"]
    );
    assert_eq!(ended["outcome"], "completed");
    assert_eq!(ended["summary"]["role"], "assistant");
    assert_eq!(ended["summary"]["content"], "the session so far");

    run(&adapter, session.as_ref(), "and now", "submit-2");
    let next = asked.try_iter().last().unwrap();
    let said = said(&next);
    assert!(said[0].starts_with("user: This conversation was compacted."));
    assert!(said[0].contains("the session so far"));
    assert_eq!(said.last().unwrap(), "user: and now");
}

#[test]
fn a_failed_compaction_is_reported_and_the_run_carries_on() {
    let refused = Turn::Reply(vec![done(StopReason::Error, "")]);
    let turns = vec![calls("{}"), refused, answers("done")];
    let adapter = adapter(config(turns));
    let session = opened_with(&adapter, policy(CompactionKind::TOKENS, 0, 1)).unwrap();
    let events = run(&adapter, session.as_ref(), "use the tool", "submit-1");
    let ended = payload(&events[at(&events, "run.compaction.ended")]);
    assert_eq!(ended["outcome"], "failed");
    assert_eq!(ended["error"]["code"], "compaction_failed");
    assert_eq!(ended["error"]["retriable"], true);
    assert_eq!(kinds(&events).last(), Some(&"run.completed"));
}

#[test]
fn an_auto_policy_compacts_once_the_history_nears_the_models_window() {
    let long = format!("{{\"path\":\"{}\"}}", "x".repeat(160_000));
    let summary = answers("<summary>long</summary>");
    let turns = vec![
        calls("{}"),
        answers("short"),
        calls(&long),
        summary,
        answers("done"),
    ];
    let adapter = adapter(windowed(turns, 100_000));
    let session = opened_with(&adapter, policy(CompactionKind::AUTO, 0, 0)).unwrap();
    let short = run(&adapter, session.as_ref(), "a little", "submit-1");
    assert!(!kinds(&short).contains(&"run.compaction.started"));
    let long = run(&adapter, session.as_ref(), "a lot", "submit-2");
    assert_eq!(
        payload(&long[at(&long, "run.compaction.ended")])["outcome"],
        "completed"
    );
}

#[test]
fn an_open_takes_a_policy_the_state_reports_and_refuses_one_it_cannot_measure() {
    let adapter = adapter(windowed(Vec::new(), 0));
    let off = policy(CompactionKind::OFF, 0, 0);
    let session = opened_with(&adapter, off.clone()).unwrap();
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.compaction_policy, Some(off));
    let unmeasurable = [
        policy(CompactionKind::TOKENS, 0, 0),
        policy(CompactionKind::SHARE, 0, 0),
        policy(CompactionKind::SHARE, 101, 0),
        policy(CompactionKind::AUTO, 0, 0),
        policy("sometimes".into(), 0, 0),
    ];
    for asked in unmeasurable {
        let refusal = opened_with(&adapter, asked.clone()).err().unwrap();
        assert_eq!(
            refused_feature(refusal),
            FEATURE_COMPACTION_POLICY,
            "{asked:?}"
        );
    }
    let windowed = super::adapter(windowed(Vec::new(), 1_000));
    let share = policy(CompactionKind::SHARE, 50, 0);
    assert!(opened_with(&windowed, share).is_ok());
}

struct Keys(Arc<dyn Streamer>, Sender<(Option<String>, Option<String>)>);

impl Streamer for Keys {
    fn stream(&self, request: TurnRequest, done: Receiver<()>) -> Receiver<Event> {
        let sent = (request.api_key.clone(), request.session_id.clone());
        self.1.send(sent).unwrap();
        self.0.stream(request, done)
    }
}

#[test]
fn the_summary_request_carries_the_runs_key_and_session() {
    let summary = answers("<summary>so far</summary>");
    let base = config(vec![calls("{}"), summary, answers("done")]);
    let (keys, sent) = unbounded();
    let config = Config {
        streamer: Arc::new(Keys(base.streamer.clone(), keys)),
        api_key: Some("key".into()),
        ..base
    };
    let adapter = adapter(config);
    let session = opened_with(&adapter, policy(CompactionKind::TOKENS, 0, 1)).unwrap();
    let events = run(&adapter, session.as_ref(), "use the tool", "submit-1");
    assert!(kinds(&events).contains(&"run.compaction.ended"));
    let sent: Vec<_> = sent.try_iter().collect();
    assert_eq!(sent.len(), 3);
    let expected = (Some("key".to_owned()), Some("session-1".to_owned()));
    assert!(sent.iter().all(|keys| *keys == expected), "{sent:?}");
}

#[test]
fn a_share_policy_measures_the_window_the_model_takes_not_one_put_aside() {
    let long = format!("{{\"path\":\"{}\"}}", "x".repeat(180_000));
    let turns = vec![
        calls(&long),
        answers("<summary>long</summary>"),
        answers("done"),
    ];
    let adapter = adapter(windowed(turns, 100_000));
    let session = block_on(
        adapter.open(OpenRequest {
            compaction_policy: Some(policy(CompactionKind::SHARE, 50, 0)),
            metadata: json!({ "oxap": { "context_window": 150_000 } })
                .as_object()
                .unwrap()
                .clone(),
            ..opening()
        }),
    )
    .unwrap();
    let events = run(&adapter, session.as_ref(), "a lot", "submit-1");
    assert_eq!(
        payload(&events[at(&events, "run.compaction.ended")])["outcome"],
        "completed"
    );
}
