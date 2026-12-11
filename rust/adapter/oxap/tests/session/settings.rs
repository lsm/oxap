use oxap_adapter_oxap::model_ref;
use oxap_protocol::{
    CompactionKind, CompactionPolicy, ReasoningLevel, SessionModelSwitchRequest,
    SessionSettingsUpdateRequest, SessionSettingsUpdateResponse, SessionState, SupportLevel,
    FEATURE_SESSION_REASONING, MODE_SESSION_LIVE, MODE_SESSION_OPEN,
};
use oxap_provider::Model;

use super::*;

#[derive(Debug, PartialEq)]
struct Sent {
    reasoning: Option<String>,
    window: u32,
    output: Option<u32>,
}

struct Heard(Sender<Sent>);

impl Streamer for Heard {
    fn stream(&self, request: TurnRequest, _: Receiver<()>) -> Receiver<Event> {
        self.0
            .send(Sent {
                reasoning: request.options.reasoning_effort.clone(),
                window: request.model.context_window,
                output: request.options.max_tokens,
            })
            .unwrap();
        let (out, events) = unbounded();
        out.send(done(StopReason::Stop, "ok")).unwrap();
        events
    }
}

struct CutOnce(Sender<Option<u32>>, std::sync::atomic::AtomicBool);

impl Streamer for CutOnce {
    fn stream(&self, request: TurnRequest, _: Receiver<()>) -> Receiver<Event> {
        self.0.send(request.options.max_tokens).unwrap();
        let first = !self.1.swap(true, std::sync::atomic::Ordering::SeqCst);
        let stop = if first {
            StopReason::Length
        } else {
            StopReason::Stop
        };
        let (out, events) = unbounded();
        out.send(done(stop, "ok")).unwrap();
        events
    }
}

fn limits_after_a_cut_off(settings: Value) -> Vec<Option<u32>> {
    let (heard, limits) = unbounded();
    let base = config(Vec::new());
    let config = Config {
        streamer: Arc::new(CutOnce(heard, Default::default())),
        model: Model {
            max_tokens: 64_000,
            ..base.model.clone()
        },
        ..base
    };
    let session = block_on(adapter(config).open(with(settings))).unwrap();
    let (_, mut stream) = submit(session.as_ref(), prompt("hi"), "submit-1").unwrap();
    drain(&mut stream, WAIT);
    limits.try_iter().collect()
}

fn heard() -> (Adapter, Receiver<Sent>) {
    let (heard, sent) = unbounded();
    let base = config(Vec::new());
    let config = Config {
        streamer: Arc::new(Heard(heard)),
        model: Model {
            context_window: 200_000,
            max_tokens: 64_000,
            ..base.model.clone()
        },
        ..base
    };
    (adapter(config), sent)
}

fn sent(session: &dyn Session, heard: &Receiver<Sent>) -> Sent {
    let (_, mut stream) = submit(session, prompt("hi"), "submit-1").unwrap();
    drain(&mut stream, WAIT);
    heard.recv_timeout(WAIT).unwrap()
}

fn with(settings: Value) -> OpenRequest {
    OpenRequest {
        metadata: json!({ "oxap": settings }).as_object().unwrap().clone(),
        ..opening()
    }
}

fn reasoning_of(session: &dyn Session) -> String {
    let state = block_on(session.state()).unwrap();
    state.reasoning_level.as_str().to_owned()
}

fn update(
    session: &dyn Session,
    request: SessionSettingsUpdateRequest,
) -> Result<(SessionSettingsUpdateResponse, SessionState), Error> {
    let updater = session
        .settings_updater()
        .expect("the session takes settings");
    block_on(updater.update_settings(request))
}

fn to_level(level: &str) -> SessionSettingsUpdateRequest {
    SessionSettingsUpdateRequest {
        session_id: "session-1".into(),
        reasoning_level: level.into(),
        ..SessionSettingsUpdateRequest::default()
    }
}

fn refused_field(error: Error) -> (String, String) {
    match error {
        Error::UnsupportedControl(control) => (control.feature, control.field),
        other => panic!("{other}, want an unsupported control"),
    }
}

#[test]
fn the_reasoning_level_is_offered_at_open_and_between_runs() {
    let (adapter, _) = heard();
    let descriptor = block_on(adapter.probe()).unwrap();
    let support = &descriptor.capabilities.features[FEATURE_SESSION_REASONING];
    assert_eq!(support.level, SupportLevel::NATIVE);
    assert_eq!(support.modes, [MODE_SESSION_OPEN, MODE_SESSION_LIVE]);
}

#[test]
fn a_session_reasons_low_with_the_models_window_and_a_bounded_output_unless_its_open_says_otherwise(
) {
    let (adapter, heard) = heard();
    let plain = open(&adapter);
    assert_eq!(reasoning_of(plain.as_ref()), "low");
    let expected = Sent {
        reasoning: Some("low".into()),
        window: 200_000,
        output: Some(32_768),
    };
    assert_eq!(sent(plain.as_ref(), &heard), expected);

    let chosen = |request| {
        let session = block_on(adapter.open(request)).unwrap();
        let level = reasoning_of(session.as_ref());
        (level, sent(session.as_ref(), &heard))
    };
    let named =
        with(json!({ "thinking_level": "high", "context_window": 100_000, "output": 4_000 }));
    let expected = Sent {
        reasoning: Some("high".into()),
        window: 100_000,
        output: Some(4_000),
    };
    assert_eq!(chosen(named), ("high".into(), expected));
    let most = chosen(with(json!({ "output": "max" }))).1;
    assert_eq!(most.output, Some(64_000));
    let capped = chosen(with(json!({ "output": 100_000 }))).1;
    assert_eq!(capped.output, Some(64_000));
    let rounded = chosen(with(json!({ "thinking_level": "minimal" })));
    assert_eq!(rounded.0, "low");

    let field = OpenRequest {
        reasoning_level: ReasoningLevel::XHIGH,
        ..with(json!({ "thinking_level": "high" }))
    };
    let (level, sent_with) = chosen(field);
    assert_eq!(level, "xhigh");
    assert_eq!(sent_with.reasoning, Some("xhigh".into()));
}

#[test]
fn an_opens_malformed_settings_are_ignored() {
    let (adapter, heard) = heard();
    let wrong = with(json!({ "thinking_level": "loud", "context_window": -1, "output": "lots" }));
    let session = block_on(adapter.open(wrong)).unwrap();
    assert_eq!(reasoning_of(session.as_ref()), "low");
    let expected = Sent {
        reasoning: Some("low".into()),
        window: 200_000,
        output: Some(32_768),
    };
    assert_eq!(sent(session.as_ref(), &heard), expected);
}

#[test]
fn an_open_asking_for_a_level_the_loop_does_not_run_is_refused() {
    let (adapter, _) = heard();
    for level in ["minimal", "ultra", "loud"] {
        let asked = OpenRequest {
            reasoning_level: level.into(),
            ..opening()
        };
        let refusal = block_on(adapter.open(asked)).err().unwrap();
        let expected = (FEATURE_SESSION_REASONING.into(), "reasoning_level".into());
        assert_eq!(refused_field(refusal), expected, "{level}");
    }
}

#[test]
fn a_live_update_sets_the_level_for_the_runs_after_it() {
    let (adapter, heard) = heard();
    let session = open(&adapter);
    let (response, state) = update(session.as_ref(), to_level("max")).unwrap();
    assert_eq!(response.session_id.as_str(), "session-1");
    assert_eq!(response.reasoning_level, ReasoningLevel::MAX);
    assert_eq!(response.previous_reasoning_level, ReasoningLevel::LOW);
    assert_eq!(state.reasoning_level, ReasoningLevel::MAX);
    assert_eq!(reasoning_of(session.as_ref()), "max");
    let turn = sent(session.as_ref(), &heard);
    assert_eq!(turn.reasoning, Some("max".into()));

    let (response, _) = update(session.as_ref(), to_level("off")).unwrap();
    assert_eq!(response.previous_reasoning_level, ReasoningLevel::MAX);
    assert_eq!(reasoning_of(session.as_ref()), "off");
}

#[test]
fn a_live_update_is_refused_without_changing_the_level() {
    let (adapter, _) = heard();
    let session = open(&adapter);
    for level in ["minimal", "ultra"] {
        let refusal = update(session.as_ref(), to_level(level)).err().unwrap();
        let expected = (FEATURE_SESSION_REASONING.into(), "reasoning_level".into());
        assert_eq!(refused_field(refusal), expected, "{level}");
    }
    let policy = SessionSettingsUpdateRequest {
        compaction_policy: Some(CompactionPolicy {
            kind: CompactionKind::TOKENS,
            ..CompactionPolicy::default()
        }),
        ..to_level("high")
    };
    let refusal = update(session.as_ref(), policy).err().unwrap();
    assert_eq!(refused_feature(refusal), "session.compaction.policy");
    let nothing = to_level("");
    assert_eq!(
        update(session.as_ref(), nothing).err(),
        Some(Error::InvalidSubmission)
    );
    let elsewhere = SessionSettingsUpdateRequest {
        session_id: "session-2".into(),
        ..to_level("high")
    };
    assert_eq!(
        update(session.as_ref(), elsewhere).err(),
        Some(Error::InvalidSubmission)
    );
    assert_eq!(reasoning_of(session.as_ref()), "low");
    block_on(session.close()).unwrap();
    assert_eq!(
        update(session.as_ref(), to_level("high")).err(),
        Some(Error::SessionClosed)
    );
}

#[test]
fn a_live_update_waits_for_the_sessions_runs_to_end() {
    let (adapter, release) = waiting_tool(config(vec![calls("{}"), answers("done")]));
    let session = open(&adapter);
    let (_, mut stream) = submit(session.as_ref(), prompt("go"), "submit-1").unwrap();
    assert_eq!(
        update(session.as_ref(), to_level("high")).err(),
        Some(Error::RunActive)
    );
    release.send(()).unwrap();
    drain(&mut stream, WAIT);
    let (response, _) = update(session.as_ref(), to_level("high")).unwrap();
    assert_eq!(response.reasoning_level, ReasoningLevel::HIGH);
}

#[test]
fn an_automatic_output_limit_is_raised_to_the_models_when_a_reply_is_cut_off() {
    let raised = limits_after_a_cut_off(json!({}));
    assert_eq!(raised, [Some(32_768), Some(64_000)]);
    let fixed = limits_after_a_cut_off(json!({ "output": 4_000 }));
    assert_eq!(fixed, [Some(4_000)]);
}

#[test]
fn a_small_context_window_shrinks_the_output_limit_to_the_room_it_leaves() {
    let (adapter, heard) = heard();
    let output_in = |window: u32| {
        let session = block_on(adapter.open(with(json!({ "context_window": window })))).unwrap();
        sent(session.as_ref(), &heard).output.unwrap()
    };
    let roomy = output_in(10_000);
    assert!((8_000..=8_976).contains(&roomy), "{roomy}");
    assert_eq!(output_in(1_000), 1_024);
    assert_eq!(output_in(1_000_000), 32_768);
}

fn live(extensions: Value, level: &str) -> SessionSettingsUpdateRequest {
    SessionSettingsUpdateRequest {
        extensions: json!({ "oxap": extensions }).as_object().unwrap().clone(),
        ..to_level(level)
    }
}

#[test]
fn a_live_update_sets_the_window_and_output_limit_for_the_runs_after_it_and_a_null_window_restores_the_models(
) {
    let (adapter, heard) = heard();
    let session = open(&adapter);
    let asked = json!({ "context_window": 100_000, "output": 4_000 });
    update(session.as_ref(), live(asked, "low")).unwrap();
    let expected = Sent {
        reasoning: Some("low".into()),
        window: 100_000,
        output: Some(4_000),
    };
    assert_eq!(sent(session.as_ref(), &heard), expected);

    let restored = json!({ "context_window": null, "output": "max" });
    update(session.as_ref(), live(restored, "low")).unwrap();
    let turn = sent(session.as_ref(), &heard);
    assert_eq!((turn.window, turn.output), (200_000, Some(64_000)));

    update(session.as_ref(), live(json!({}), "low")).unwrap();
    let turn = sent(session.as_ref(), &heard);
    assert_eq!((turn.window, turn.output), (200_000, Some(64_000)));
}

#[test]
fn a_refused_live_window_or_output_limit_changes_none_of_the_settings_the_level_included() {
    let (adapter, heard) = heard();
    let session = open(&adapter);
    let refused = [
        json!({ "context_window": 0 }),
        json!({ "context_window": -1 }),
        json!({ "context_window": "wide" }),
        json!({ "context_window": 200_001 }),
        json!({ "output": "lots" }),
        json!({ "output": 0 }),
        json!({ "output": 64_001 }),
        json!({ "context_window": 2_048, "output": 4_000_000_000_u64 }),
    ];
    for settings in refused {
        let refusal = update(session.as_ref(), live(settings.clone(), "high"))
            .err()
            .unwrap();
        assert!(
            matches!(refusal, Error::InvalidSubmissionDetail(_)),
            "{settings}: {refusal}"
        );
    }
    assert_eq!(reasoning_of(session.as_ref()), "low");
    let expected = Sent {
        reasoning: Some("low".into()),
        window: 200_000,
        output: Some(32_768),
    };
    assert_eq!(sent(session.as_ref(), &heard), expected);
}

fn two_models() -> (Adapter, Receiver<Sent>, String, String) {
    let (adapter, heard) = heard();
    let wide = Model {
        context_window: 200_000,
        ..config(Vec::new()).model
    };
    let narrow = Model {
        id: "narrow".into(),
        context_window: 100_000,
        ..wide.clone()
    };
    let ids = (model_ref(&wide), model_ref(&narrow));
    (adapter.with_models(vec![narrow]), heard, ids.0, ids.1)
}

fn switch_to(session: &dyn Session, model_id: &str) {
    let switcher = session.model_switcher().expect("the session switches");
    block_on(switcher.switch_model(SessionModelSwitchRequest {
        session_id: "session-1".into(),
        model_id: model_id.into(),
        ..SessionModelSwitchRequest::default()
    }))
    .unwrap();
}

#[test]
fn a_window_too_large_for_a_newly_chosen_model_is_put_aside_and_restored_on_switching_back() {
    let (adapter, heard, wide, narrow) = two_models();
    let session = open(&adapter);
    let asked = json!({ "context_window": 150_000 });
    update(session.as_ref(), live(asked, "low")).unwrap();

    switch_to(session.as_ref(), &narrow);
    assert_eq!(sent(session.as_ref(), &heard).window, 100_000);
    update(session.as_ref(), live(json!({ "output": 4_000 }), "low")).unwrap();
    assert_eq!(sent(session.as_ref(), &heard).window, 100_000);

    switch_to(session.as_ref(), &wide);
    assert_eq!(sent(session.as_ref(), &heard).window, 150_000);
}

#[test]
fn a_window_set_while_one_is_put_aside_replaces_it() {
    let (adapter, heard, wide, narrow) = two_models();
    let session = open(&adapter);
    let asked = json!({ "context_window": 150_000 });
    update(session.as_ref(), live(asked, "low")).unwrap();
    switch_to(session.as_ref(), &narrow);
    let restored = json!({ "context_window": null });
    update(session.as_ref(), live(restored, "low")).unwrap();
    switch_to(session.as_ref(), &wide);
    assert_eq!(sent(session.as_ref(), &heard).window, 200_000);
}

#[test]
fn an_open_window_too_large_for_the_model_waits_for_one_that_takes_it() {
    let (adapter, heard, wide, narrow) = two_models();
    let opened = json!({ "model": narrow, "context_window": 150_000 });
    let session = block_on(adapter.open(with(opened))).unwrap();
    assert_eq!(sent(session.as_ref(), &heard).window, 100_000);
    switch_to(session.as_ref(), &wide);
    assert_eq!(sent(session.as_ref(), &heard).window, 150_000);
}

#[test]
fn a_window_up_to_the_catalogs_ceiling_is_taken_at_open_and_live_on_a_model_whose_own_window_is_smaller(
) {
    let (heard, sent_to) = unbounded();
    let base = config(Vec::new());
    let codex = Model {
        provider: "openai-codex".into(),
        api: "openai-codex-responses".into(),
        id: "codex".into(),
        context_window: 400_000,
        max_tokens: 64_000,
        ..Model::default()
    };
    let config = Config {
        streamer: Arc::new(Heard(heard)),
        model: codex,
        ..base
    };
    let adapter = adapter(config);
    let opened = json!({ "context_window": 1_000_000 });
    let session = block_on(adapter.open(with(opened))).unwrap();
    assert_eq!(sent(session.as_ref(), &sent_to).window, 1_000_000);

    let asked = json!({ "context_window": 800_000 });
    update(session.as_ref(), live(asked, "low")).unwrap();
    assert_eq!(sent(session.as_ref(), &sent_to).window, 800_000);
    let above = json!({ "context_window": 1_000_001 });
    let refusal = update(session.as_ref(), live(above, "low")).err();
    assert!(matches!(refusal, Some(Error::InvalidSubmissionDetail(_))));
}
