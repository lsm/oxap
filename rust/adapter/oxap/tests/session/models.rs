use oxap_adapter_oxap::CAPABILITY_REVISION;
use oxap_protocol::{ModelDescriptor, ModelsRequest, SupportLevel, FEATURE_MODELS_LIST};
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
