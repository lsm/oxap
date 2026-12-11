use oxap_adapter_oxap::CAPABILITY_REVISION;
use oxap_protocol::{
    ModelDescriptor, ModelsRequest, SessionModelSwitchRequest, SessionModelSwitchResponse,
    SessionState, SupportLevel, FEATURE_MODELS_LIST, FEATURE_MODEL_SELECTION,
    FEATURE_SESSION_MODEL_SWITCH,
};
use oxap_provider::Model;

use super::*;

const CHOSEN: &str = "anthropic/anthropic-messages@claude.x";

struct Heard(Sender<String>);

impl Streamer for Heard {
    fn stream(&self, request: TurnRequest, _: Receiver<()>) -> Receiver<Event> {
        let model = &request.model;
        let key = request.api_key.map(|key| format!(" with {key}"));
        let named = format!("{}/{}@{}", model.provider, model.api, model.id);
        self.0.send(named + &key.unwrap_or_default()).unwrap();
        let (out, events) = unbounded();
        out.send(done(StopReason::Stop, "ok")).unwrap();
        events
    }
}

fn catalog() -> Vec<Model> {
    let model = |provider: &str, api: &str, id: &str, name: &str, window| Model {
        provider: provider.into(),
        api: api.into(),
        id: id.into(),
        name: name.into(),
        context_window: window,
        ..Model::default()
    };
    vec![
        model("local", "openai-completions", "m", "Local", 1000),
        model("anthropic", "anthropic-messages", "claude.x", "", 0),
        model("openai", "openai-codex-responses", "gpt", "Codex", 0),
    ]
}

fn catalogued() -> (Adapter, Receiver<String>) {
    let (heard, models) = unbounded();
    let config = Config {
        streamer: Arc::new(Heard(heard)),
        ..config(Vec::new())
    };
    let adapter = adapter(config).with_models(catalog());
    (adapter, models)
}

fn opening_on(model: Option<&str>) -> OpenRequest {
    let metadata = match model {
        Some(model) => json!({ "oxap": { "model": model } }),
        None => json!({}),
    };
    OpenRequest {
        metadata: metadata.as_object().unwrap().clone(),
        ..opening()
    }
}

fn listed(
    session: &dyn Session,
    session_id: &str,
) -> Result<(String, Vec<ModelDescriptor>), Error> {
    let lister = session.model_lister().expect("the session lists models");
    let catalog = block_on(lister.models(ModelsRequest {
        session_id: session_id.into(),
        allow_degraded_features: vec![FEATURE_MODELS_LIST.into()],
    }))?;
    assert_eq!(catalog.revision, CAPABILITY_REVISION);
    assert_eq!(catalog.models.session_id.as_str(), "session-1");
    Ok((catalog.models.current_model_id, catalog.models.models))
}

fn runs_on(session: &dyn Session, models: &Receiver<String>) -> (String, String) {
    let (admission, mut stream) = submit(session, prompt("hi"), "submit-1").unwrap();
    drain(&mut stream, WAIT);
    let used = models.recv_timeout(WAIT).unwrap();
    (admission.model_id, used)
}

#[test]
fn the_model_list_is_the_adapters_catalog_with_the_sessions_model_as_default() {
    let (adapter, _) = catalogued();
    let descriptor = block_on(adapter.probe()).unwrap();
    let support = &descriptor.capabilities.features[FEATURE_MODELS_LIST];
    assert_eq!(support.level, SupportLevel::DEGRADED);
    let session = block_on(adapter.open(opening_on(None))).unwrap();

    let lister = session.model_lister().unwrap();
    let unopted = block_on(lister.models(ModelsRequest {
        session_id: "session-1".into(),
        ..ModelsRequest::default()
    }));
    assert_eq!(
        unopted.err(),
        Some(Error::DegradedControl(FEATURE_MODELS_LIST.into()))
    );
    assert_eq!(
        listed(session.as_ref(), "session-2").err(),
        Some(Error::InvalidSubmission)
    );

    let (current, models) = listed(session.as_ref(), "").unwrap();
    assert_eq!(current, MODEL);
    let summary: Vec<_> = models
        .iter()
        .map(|model| {
            (
                model.id.as_str(),
                model.display_name.as_str(),
                model.provider_id.as_str(),
                model.context_window,
                model.default,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (MODEL, "Local", "local", 1000, true),
            (CHOSEN, "", "anthropic", 0, false),
            (
                "openai/openai-codex-responses@gpt",
                "Codex",
                "openai",
                0,
                false
            ),
        ]
    );
}

#[test]
fn an_open_runs_on_the_model_it_names_and_the_list_follows() {
    let (adapter, models) = catalogued();
    let session = block_on(adapter.open(opening_on(Some(CHOSEN)))).unwrap();
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.current_model_id, CHOSEN);
    let (current, listed) = listed(session.as_ref(), "session-1").unwrap();
    assert_eq!(current, CHOSEN);
    let defaults: Vec<_> = listed.iter().filter(|model| model.default).collect();
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0].id, CHOSEN);
    assert_eq!(
        runs_on(session.as_ref(), &models),
        (CHOSEN.into(), CHOSEN.into())
    );
}

#[test]
fn an_open_may_name_a_model_by_its_provider_wire() {
    let (adapter, models) = catalogued();
    let named = |wanted: &str| {
        let session = block_on(adapter.open(opening_on(Some(wanted)))).unwrap();
        runs_on(session.as_ref(), &models).1
    };
    assert_eq!(named("local/openai-chat-completions@m"), MODEL);
    assert_eq!(
        named("openai/openai-responses@gpt"),
        "openai/openai-codex-responses@gpt"
    );
}

#[test]
fn an_open_naming_a_model_outside_the_catalog_is_refused() {
    let (adapter, _) = catalogued();
    for wanted in [
        "local/openai-completions@other",
        "remote/openai-completions@m",
        "local/anthropic-messages@m",
        "local/openai-responses@m",
    ] {
        let refusal = block_on(adapter.open(opening_on(Some(wanted)))).err();
        assert_eq!(
            refusal,
            Some(Error::ModelNotFound(wanted.into())),
            "{wanted}"
        );
    }
    let unnamed = block_on(adapter.open(opening_on(Some("")))).unwrap();
    assert_eq!(block_on(unnamed.state()).unwrap().current_model_id, MODEL);
}

#[test]
fn the_sessions_own_model_is_listed_when_the_catalog_omits_it() {
    let others = catalog().split_off(1);
    for models in [Vec::new(), others] {
        let adapter = adapter(config(Vec::new())).with_models(models.clone());
        let session = block_on(adapter.open(opening_on(None))).unwrap();
        let (current, listed) = listed(session.as_ref(), "").unwrap();
        assert_eq!(current, MODEL);
        let ids: Vec<_> = listed.iter().map(|model| model.id.as_str()).collect();
        assert_eq!(ids.len(), models.len() + 1, "{ids:?}");
        let defaults: Vec<_> = listed.iter().filter(|model| model.default).collect();
        assert_eq!(defaults.len(), 1, "{ids:?}");
        assert_eq!(defaults[0].id, MODEL);
    }
}

#[test]
fn an_open_may_name_the_adapters_own_model_when_the_catalog_omits_it() {
    let others = catalog().split_off(1);
    for models in [Vec::new(), others] {
        let adapter = adapter(config(Vec::new())).with_models(models);
        let session = block_on(adapter.open(opening_on(Some(MODEL)))).unwrap();
        assert_eq!(block_on(session.state()).unwrap().current_model_id, MODEL);
    }
}

#[test]
fn a_fixed_key_reaches_only_the_provider_of_the_adapters_own_model() {
    let (heard, models) = unbounded();
    let config = Config {
        streamer: Arc::new(Heard(heard)),
        api_key: Some("local-key".into()),
        ..config(Vec::new())
    };
    let adapter = adapter(config).with_models(catalog());
    let on = |wanted| {
        let session = block_on(adapter.open(opening_on(Some(wanted)))).unwrap();
        runs_on(session.as_ref(), &models).1
    };
    assert_eq!(on(MODEL), format!("{MODEL} with local-key"));
    assert_eq!(on(CHOSEN), CHOSEN);
}

#[test]
fn a_closed_session_refuses_the_model_list() {
    let (adapter, _) = catalogued();
    let session = block_on(adapter.open(opening_on(None))).unwrap();
    block_on(session.close()).unwrap();
    assert_eq!(
        listed(session.as_ref(), "session-1").err(),
        Some(Error::SessionClosed)
    );
}

fn switched(
    session: &dyn Session,
    session_id: &str,
    model_id: &str,
) -> Result<(SessionModelSwitchResponse, SessionState), Error> {
    let switcher = session
        .model_switcher()
        .expect("the session switches models");
    block_on(switcher.switch_model(SessionModelSwitchRequest {
        session_id: session_id.into(),
        model_id: model_id.into(),
        ..SessionModelSwitchRequest::default()
    }))
}

fn on_model(model_id: &str) -> MessageSubmitRequest {
    MessageSubmitRequest {
        model_id: Some(model_id.into()),
        delivery: RequestedDeliveryMode::AUTO,
        ..prompt("hi")
    }
}

#[test]
fn a_switch_moves_the_sessions_model_for_the_runs_after_it() {
    let (adapter, models) = catalogued();
    let descriptor = block_on(adapter.probe()).unwrap();
    let support = &descriptor.capabilities.features[FEATURE_SESSION_MODEL_SWITCH];
    assert_eq!(support.level, SupportLevel::NATIVE);
    let session = block_on(adapter.open(opening_on(None))).unwrap();

    let (response, state) = switched(session.as_ref(), "session-1", CHOSEN).unwrap();
    assert_eq!(response.session_id.as_str(), "session-1");
    assert_eq!(response.model_id, CHOSEN);
    assert_eq!(response.previous_model_id, MODEL);
    assert_eq!(state.current_model_id, CHOSEN);
    assert_eq!(listed(session.as_ref(), "").unwrap().0, CHOSEN);
    assert_eq!(
        runs_on(session.as_ref(), &models),
        (CHOSEN.into(), CHOSEN.into())
    );

    let (response, _) = switched(session.as_ref(), "session-1", MODEL).unwrap();
    assert_eq!(response.model_id, MODEL);
    assert_eq!(response.previous_model_id, CHOSEN);
}

#[test]
fn a_switch_is_refused_outside_the_catalog_another_session_and_a_closed_one() {
    let (adapter, _) = catalogued();
    let session = block_on(adapter.open(opening_on(None))).unwrap();
    let missing = "local/openai-completions@other";
    assert_eq!(
        switched(session.as_ref(), "session-1", missing).err(),
        Some(Error::ModelNotFound(missing.into()))
    );
    assert_eq!(
        switched(session.as_ref(), "session-2", CHOSEN).err(),
        Some(Error::InvalidSubmission)
    );
    assert_eq!(block_on(session.state()).unwrap().current_model_id, MODEL);
    block_on(session.close()).unwrap();
    assert_eq!(
        switched(session.as_ref(), "session-1", CHOSEN).err(),
        Some(Error::SessionClosed)
    );
}

#[test]
fn a_switch_waits_for_the_sessions_runs_to_end() {
    let (adapter, release) = waiting_tool(config(vec![calls("{}"), answers("done")]));
    let adapter = adapter.with_models(catalog());
    let session = block_on(adapter.open(opening_on(None))).unwrap();
    let (_, mut stream) = submit(session.as_ref(), prompt("go"), "submit-1").unwrap();
    assert_eq!(
        switched(session.as_ref(), "session-1", CHOSEN).err(),
        Some(Error::RunActive)
    );
    release.send(()).unwrap();
    drain(&mut stream, WAIT);
    let (response, _) = switched(session.as_ref(), "session-1", CHOSEN).unwrap();
    assert_eq!(response.model_id, CHOSEN);
}

#[test]
fn a_run_on_its_own_model_leaves_the_sessions_model_as_it_was() {
    let (adapter, models) = catalogued();
    let descriptor = block_on(adapter.probe()).unwrap();
    let support = &descriptor.capabilities.features[FEATURE_MODEL_SELECTION];
    assert_eq!(
        (support.level.clone(), support.scope.as_str()),
        (SupportLevel::NATIVE, "run")
    );
    let session = block_on(adapter.open(opening_on(None))).unwrap();

    let (admission, mut stream) = submit(session.as_ref(), on_model(CHOSEN), "submit-1").unwrap();
    assert_eq!(admission.model_id, CHOSEN);
    let events = drain(&mut stream, WAIT);
    let named = |kind: &str| {
        let event = events
            .iter()
            .find(|event| event.envelope_type.as_str() == kind);
        payload(event.unwrap())["model_id"].clone()
    };
    assert_eq!(named("run.started"), CHOSEN);
    assert_eq!(named("run.completed"), CHOSEN);
    valid_as(&adapter, on_model(CHOSEN), admission, events);
    assert_eq!(models.recv_timeout(WAIT).unwrap(), CHOSEN);

    assert_eq!(block_on(session.state()).unwrap().current_model_id, MODEL);
    let (admission, mut stream) = submit(session.as_ref(), prompt("again"), "submit-2").unwrap();
    drain(&mut stream, WAIT);
    assert_eq!(admission.model_id, MODEL);
    assert_eq!(models.recv_timeout(WAIT).unwrap(), MODEL);
}

#[test]
fn a_switch_or_a_run_naming_a_model_by_wire_is_refused_and_changes_nothing() {
    let (adapter, _) = catalogued();
    let session = block_on(adapter.open(opening_on(None))).unwrap();
    let wire = "openai/openai-responses@gpt";
    assert_eq!(
        switched(session.as_ref(), "session-1", wire).err(),
        Some(Error::ModelNotFound(wire.into()))
    );
    let refusal = submit(session.as_ref(), on_model(wire), "submit-1").err();
    assert_eq!(refusal, Some(Error::ModelNotFound(wire.into())));
    let state = block_on(session.state()).unwrap();
    assert_eq!(
        (state.current_model_id.as_str(), state.status),
        (MODEL, SessionStatus::IDLE)
    );
}

#[test]
fn a_run_naming_a_model_outside_the_catalog_is_refused() {
    let (adapter, _) = catalogued();
    let session = block_on(adapter.open(opening_on(None))).unwrap();
    let missing = "remote/openai-completions@m";
    let refusal = submit(session.as_ref(), on_model(missing), "submit-1").err();
    assert_eq!(refusal, Some(Error::ModelNotFound(missing.into())));
    assert_eq!(
        block_on(session.state()).unwrap().status,
        SessionStatus::IDLE
    );
}

#[test]
fn the_fixed_key_follows_the_model_a_switch_or_a_run_names() {
    let (heard, models) = unbounded();
    let config = Config {
        streamer: Arc::new(Heard(heard)),
        api_key: Some("local-key".into()),
        ..config(Vec::new())
    };
    let adapter = adapter(config).with_models(catalog());
    let session = block_on(adapter.open(opening_on(Some(CHOSEN)))).unwrap();
    switched(session.as_ref(), "session-1", MODEL).unwrap();
    assert_eq!(
        runs_on(session.as_ref(), &models).1,
        format!("{MODEL} with local-key")
    );

    let (_, mut stream) = submit(session.as_ref(), on_model(CHOSEN), "submit-2").unwrap();
    drain(&mut stream, WAIT);
    assert_eq!(models.recv_timeout(WAIT).unwrap(), CHOSEN);
}

#[test]
fn a_reopen_runs_on_the_model_its_binding_recorded_and_is_refused_when_it_is_gone() {
    let store = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("reopen-bound-model");
    let _absent_on_a_first_run = std::fs::remove_dir_all(&store);
    let (adapter, _models) = catalogued();
    let adapter = adapter.with_session_store(&store);
    let session = block_on(adapter.open(opening_on(Some(CHOSEN)))).unwrap();
    run(&adapter, session.as_ref(), "hi", "submit-1");
    block_on(session.close()).unwrap();

    let reopening = |bound: &str| OpenRequest {
        session_id: "session-1".into(),
        reopen: true,
        bound_model_id: bound.into(),
        ..opening()
    };
    let reopened = block_on(adapter.open(reopening(CHOSEN))).unwrap();
    assert_eq!(block_on(reopened.state()).unwrap().current_model_id, CHOSEN);
    block_on(reopened.close()).unwrap();
    let gone = block_on(adapter.open(reopening("anthropic/anthropic-messages@retired")));
    assert!(
        matches!(gone, Err(Error::ModelNotFound(_))),
        "{:?}",
        gone.err()
    );
}
