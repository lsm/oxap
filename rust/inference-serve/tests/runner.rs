use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use oxap_inference_serve::{
    CreateRequest, Envelope, Launch, Runner, CODE_CREDENTIAL_EXPIRED, CODE_CREDENTIAL_MISSING,
    CODE_CREDENTIAL_REJECTED, CODE_INVALID_REQUEST, CODE_MODEL_NOT_FOUND,
    CODE_PROVIDER_UNAVAILABLE, CODE_UNSUPPORTED_FEATURE,
};
use oxap_provider::{ListedModel, Model, ToolChoice};
use oxap_provider_catalog::{
    Catalog, Endpoint, EnvironmentValue, HeaderValue, Provider, StoredCredential,
};
use serde_json::Value;

const PARITY_MODEL_REF: &str = "deepseek/openai-chat-completions@deepseek-v4-pro";

fn serving_deepseek() -> Runner {
    Runner {
        catalog: Catalog {
            providers: vec![
                Provider {
                    id: "deepseek".into(),
                    auth: vec!["api_key".into()],
                    credential_env: vec!["DEEPSEEK_API_KEY".into()],
                    wires: vec!["openai-completions".into()],
                    ..Provider::default()
                },
                Provider {
                    id: "ollama".into(),
                    auth: vec!["none".into(), "api_key".into()],
                    wires: vec!["ollama".into()],
                    ..Provider::default()
                },
            ],
        },
        environment: vec![EnvironmentValue::new("DEEPSEEK_API_KEY", "sk-oxap-test")],
        models: vec![listed("deepseek", "openai-completions", "deepseek-v4-pro")],
        new_id: Some(Box::new(|| "i1".into())),
        ..Runner::default()
    }
}

fn listed(provider: &str, api: &str, id: &str) -> ListedModel {
    ListedModel {
        model: Model {
            id: id.into(),
            api: api.into(),
            provider: provider.into(),
            ..Model::default()
        },
        name: id.into(),
        context_window: 0,
        image_input: false,
        discovered: false,
        published: Default::default(),
    }
}

fn outcome_with(runner: &Runner, payload: &str) -> (Vec<Envelope>, Option<Launch>) {
    let request: CreateRequest = serde_json::from_str(payload).unwrap();
    let mut out = Vec::new();
    let launch = runner.create("c0", &request, &mut |envelope| out.push(envelope));
    (out, launch)
}

fn outcome(runner: &Runner, reference: &str, messages: &str) -> (Vec<Envelope>, Option<Launch>) {
    outcome_with(
        runner,
        &format!(r#"{{"model_ref":"{reference}","messages":{messages}}}"#),
    )
}

fn payload(envelope: &Envelope) -> Value {
    serde_json::from_str(envelope.payload.get()).unwrap()
}

fn kinds(out: &[Envelope]) -> Vec<&str> {
    out.iter().map(|envelope| envelope.kind.as_str()).collect()
}

fn refusal_code(out: &[Envelope]) -> String {
    assert_eq!(
        kinds(out),
        ["inference.create.response"],
        "want one refusal"
    );
    assert_eq!(
        out[0].inference_id, None,
        "a refusal allocates no inference"
    );
    let held = payload(&out[0]);
    assert_eq!(held["accepted"], false);
    held["error"]["code"].as_str().unwrap().to_owned()
}

fn failure_code(out: &[Envelope]) -> String {
    assert_eq!(
        kinds(out),
        ["inference.create.response", "inference.failed"],
        "want accepted then failed"
    );
    assert_eq!(payload(&out[0])["accepted"], true);
    assert_eq!(out[1].inference_id.as_deref(), Some("i1"));
    payload(&out[1])["error"]["code"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_create_is_refused_before_anything_is_allocated_when_it_cannot_be_served() {
    let cases = [
        ("deepseek", "[]", CODE_INVALID_REQUEST),
        (
            "openai/openai-chat-completions@gpt",
            "[]",
            CODE_MODEL_NOT_FOUND,
        ),
        (
            PARITY_MODEL_REF,
            r#"[{"role":"tool","content":"x"}]"#,
            CODE_UNSUPPORTED_FEATURE,
        ),
        (
            "deepseek/anthropic-messages@deepseek-v4-pro",
            "[]",
            CODE_INVALID_REQUEST,
        ),
        (
            "google/other:no-such-wire@gemini-2.5-pro",
            "[]",
            CODE_UNSUPPORTED_FEATURE,
        ),
    ];
    for (reference, messages, want) in cases {
        let (out, launch) = outcome(&serving_deepseek(), reference, messages);
        assert_eq!(refusal_code(&out), want, "{reference} {messages}");
        assert!(launch.is_none());
    }
}

#[test]
fn a_provider_this_endpoint_does_not_serve_is_refused_as_oxap_refuses_it() {
    let unserved = |edit: &dyn Fn(&mut Runner)| {
        let mut runner = serving_deepseek();
        runner.models.clear();
        edit(&mut runner);
        runner
    };
    let cases: [(Runner, &str, &str); 5] = [
        (
            unserved(&|runner| runner.environment.clear()),
            PARITY_MODEL_REF,
            CODE_CREDENTIAL_MISSING,
        ),
        (
            unserved(&|runner| runner.key_refused = vec!["deepseek".into()]),
            PARITY_MODEL_REF,
            CODE_CREDENTIAL_REJECTED,
        ),
        (
            unserved(&|_| {}),
            PARITY_MODEL_REF,
            CODE_PROVIDER_UNAVAILABLE,
        ),
        (
            unserved(&|_| {}),
            "ollama/openai-chat-completions@m",
            CODE_MODEL_NOT_FOUND,
        ),
        (
            unserved(&|_| {}),
            "nope/openai-chat-completions@m",
            CODE_MODEL_NOT_FOUND,
        ),
    ];
    for (runner, reference, want) in cases {
        let (out, _) = outcome(&runner, reference, "[]");
        assert_eq!(refusal_code(&out), want, "{reference}");
    }
}

#[test]
fn a_credential_ref_or_a_malformed_tool_choice_is_refused() {
    let base = format!(
        r#""model_ref":"{PARITY_MODEL_REF}","messages":[{{"role":"user","content":"hi"}}]"#
    );
    for (extra, want) in [
        (r#""credential_ref":"cr1""#, CODE_CREDENTIAL_MISSING),
        (r#""tool_choice":"sometimes""#, CODE_INVALID_REQUEST),
        (r#""tool_choice":{}"#, CODE_INVALID_REQUEST),
        (r#""top_p":0.9"#, CODE_UNSUPPORTED_FEATURE),
    ] {
        let (out, _) = outcome_with(&serving_deepseek(), &format!("{{{base},{extra}}}"));
        assert_eq!(refusal_code(&out), want, "{extra}");
    }
}

#[test]
fn a_responses_create_carrying_temperature_or_tool_choice_is_refused_not_dropped() {
    let mut runner = serving_deepseek();
    runner
        .models
        .push(listed("deepseek", "openai-responses", "deepseek-v4-pro"));
    let base = r#""model_ref":"deepseek/openai-responses@deepseek-v4-pro","messages":[{"role":"user","content":"hi"}]"#;
    for extra in [r#""temperature":0.2"#, r#""tool_choice":"required""#] {
        let (out, launch) = outcome_with(&runner, &format!("{{{base},{extra}}}"));
        assert_eq!(refusal_code(&out), CODE_UNSUPPORTED_FEATURE, "{extra}");
        assert!(launch.is_none(), "{extra}");
    }
    let (_, launch) = outcome_with(&runner, &format!("{{{base}}}"));
    assert!(launch.is_some());
}

#[test]
fn an_ollama_create_carrying_tool_choice_is_refused_not_dropped() {
    let mut runner = serving_deepseek();
    runner.models.push(listed("ollama", "ollama", "llama3"));
    runner.models[1].model.allows_anonymous = true;
    let base = r#""model_ref":"ollama/other:ollama-chat@llama3","messages":[{"role":"user","content":"hi"}]"#;
    let (out, launch) = outcome_with(&runner, &format!(r#"{{{base},"tool_choice":"required"}}"#));
    assert_eq!(refusal_code(&out), CODE_UNSUPPORTED_FEATURE);
    assert!(launch.is_none());
    let (_, launch) = outcome_with(&runner, &format!(r#"{{{base},"temperature":0.2}}"#));
    assert!(launch.is_some());
}

#[test]
fn a_model_the_provider_does_not_serve_is_accepted_then_fails_before_any_credential() {
    let mut runner = serving_deepseek();
    runner.environment.clear();
    let (out, launch) = outcome(
        &runner,
        "deepseek/openai-chat-completions@no-such-model",
        r#"[{"role":"user","content":"hi"}]"#,
    );
    assert_eq!(failure_code(&out), CODE_MODEL_NOT_FOUND);
    assert!(launch.is_none());
}

#[test]
fn a_served_provider_with_no_credential_is_accepted_then_fails_as_oxap_does() {
    let mut runner = serving_deepseek();
    runner.environment.clear();
    let (out, _) = outcome(
        &runner,
        PARITY_MODEL_REF,
        r#"[{"role":"user","content":"hi"}]"#,
    );
    assert_eq!(failure_code(&out), CODE_CREDENTIAL_MISSING);
}

#[test]
fn a_vendor_the_policy_blocks_from_anonymous_use_still_needs_a_key() {
    let mut runner = serving_deepseek();
    runner.environment.clear();
    runner.models[0].model.allows_anonymous = true;
    let (out, _) = outcome(
        &runner,
        PARITY_MODEL_REF,
        r#"[{"role":"user","content":"hi"}]"#,
    );
    assert_eq!(failure_code(&out), CODE_CREDENTIAL_MISSING);
}

fn stored_key(_: &str) -> Option<StoredCredential> {
    Some(StoredCredential {
        api_key: Some("sk-oxap-stored".into()),
        oauth_access: None,
    })
}

#[test]
fn a_stored_credential_serves_as_an_environment_one_does() {
    let mut unserved = serving_deepseek();
    unserved.models.clear();
    unserved.environment.clear();
    unserved.stored = Some(Box::new(stored_key));
    let (out, _) = outcome(&unserved, PARITY_MODEL_REF, "[]");
    assert_eq!(refusal_code(&out), CODE_PROVIDER_UNAVAILABLE);

    let mut served = serving_deepseek();
    served.environment.clear();
    served.stored = Some(Box::new(stored_key));
    let (out, launch) = outcome(
        &served,
        PARITY_MODEL_REF,
        r#"[{"role":"user","content":"hi"}]"#,
    );
    assert_eq!(kinds(&out), ["inference.create.response"]);
    assert_eq!(launch.unwrap().turn.key, "sk-oxap-stored");
}

#[test]
fn a_missing_provider_header_fails_the_accepted_inference() {
    let mut runner = serving_deepseek();
    runner.catalog.providers[0].headers.insert(
        "x-org".into(),
        HeaderValue::Environment {
            env: "DEEPSEEK_ORG".into(),
        },
    );
    let (out, _) = outcome(
        &runner,
        PARITY_MODEL_REF,
        r#"[{"role":"user","content":"hi"}]"#,
    );
    assert_eq!(failure_code(&out), CODE_INVALID_REQUEST);
    runner
        .environment
        .push(EnvironmentValue::new("DEEPSEEK_ORG", "org-1"));
    let (_, launch) = outcome(
        &runner,
        PARITY_MODEL_REF,
        r#"[{"role":"user","content":"hi"}]"#,
    );
    assert_eq!(launch.unwrap().turn.headers["x-org"], "org-1");
}

#[test]
fn both_wires_launch_with_the_requested_token_cap_temperature_and_tool_choice() {
    for wire in ["openai-completions", "anthropic-messages"] {
        let mut runner = serving_deepseek();
        runner.catalog.providers[0].wires = vec![wire.into()];
        runner.models[0].model.api = wire.into();
        let component = if wire == "openai-completions" {
            "openai-chat-completions"
        } else {
            wire
        };
        let (out, launch) = outcome_with(
            &runner,
            &format!(
                r#"{{"model_ref":"deepseek/{component}@deepseek-v4-pro","messages":[{{"role":"user","content":"hi"}}],"max_output_tokens":77,"temperature":0.25,"tool_choice":{{"function":"lookup"}}}}"#
            ),
        );
        assert_eq!(kinds(&out), ["inference.create.response"], "{wire}");
        let launch = launch.unwrap();
        assert_eq!(launch.turn.model.api, wire);
        assert_eq!(launch.turn.key, "sk-oxap-test");
        let named = Some(ToolChoice::Function("lookup".into()));
        assert_eq!(
            (
                launch.turn.options.max_tokens,
                launch.turn.options.temperature
            ),
            (Some(77), Some(0.25))
        );
        assert_eq!(launch.turn.options.tool_choice, named);
        assert_eq!(
            (
                launch.turn.anthropic.max_tokens,
                launch.turn.anthropic.temperature
            ),
            (Some(77), Some(0.25))
        );
        assert_eq!(launch.turn.anthropic.tool_choice, named);
        assert_eq!(launch.turn.conversation.messages.len(), 1);
    }
}

fn create_naming(runner: &Runner, credential_ref: &str) -> (Vec<Envelope>, Option<Launch>) {
    let body = format!(
        r#"{{"model_ref":"{PARITY_MODEL_REF}","credential_ref":"{credential_ref}","messages":[{{"role":"user","content":"hi"}}]}}"#
    );
    outcome_with(runner, &body)
}

#[test]
fn a_live_granted_reference_sends_its_key_in_place_of_the_hosts_own() {
    let mut runner = serving_deepseek();
    runner.now = Some(Arc::new(|| 1_000));
    let reference = runner.grants.bind("deepseek", "sk-granted".into(), 1_001);
    let (out, launch) = create_naming(&runner, &reference);
    assert_eq!(kinds(&out), ["inference.create.response"]);
    assert_eq!(launch.unwrap().turn.key, "sk-granted");
}

#[test]
fn a_granted_reference_is_refused_credential_expired_from_its_expiry_on() {
    let clock = Arc::new(AtomicI64::new(1_000));
    let mut runner = serving_deepseek();
    let now = clock.clone();
    runner.now = Some(Arc::new(move || now.load(Ordering::SeqCst)));
    let reference = runner.grants.bind("deepseek", "sk-granted".into(), 2_000);
    clock.store(2_000, Ordering::SeqCst);
    let (out, launch) = create_naming(&runner, &reference);
    assert_eq!(refusal_code(&out), CODE_CREDENTIAL_EXPIRED);
    assert!(launch.is_none());
    clock.store(1_000, Ordering::SeqCst);
    let (out, _) = create_naming(&runner, &reference);
    assert_eq!(refusal_code(&out), CODE_CREDENTIAL_EXPIRED);
}

#[test]
fn a_reference_granted_for_another_provider_names_no_credential() {
    let runner = serving_deepseek();
    let reference = runner
        .grants
        .bind("anthropic", "sk-granted".into(), i64::MAX);
    let (out, _) = create_naming(&runner, &reference);
    assert_eq!(refusal_code(&out), CODE_CREDENTIAL_MISSING);
}

#[test]
fn a_released_reference_names_no_credential() {
    let runner = serving_deepseek();
    let reference = runner
        .grants
        .bind("deepseek", "sk-granted".into(), i64::MAX);
    runner.grants.release();
    let (out, launch) = create_naming(&runner, &reference);
    assert_eq!(refusal_code(&out), CODE_CREDENTIAL_MISSING);
    assert!(launch.is_none());
}

const AWAITING_MODEL_REF: &str = "acme/anthropic-messages@acme-large";

fn serving_deepseek_with_acme_awaiting() -> Runner {
    let mut runner = serving_deepseek();
    runner.catalog.providers.push(Provider {
        id: "acme".into(),
        auth: vec!["api_key".into()],
        wires: vec!["anthropic-messages".into()],
        endpoints: vec![Endpoint {
            wire: "anthropic-messages".into(),
            base_url: "https://acme.test".into(),
            ..Endpoint::default()
        }],
        max_tokens: 4_096,
        ..Provider::default()
    });
    runner
}

fn create_awaiting(runner: &Runner, credential_ref: &str) -> (Vec<Envelope>, Option<Launch>) {
    let body = format!(
        r#"{{"model_ref":"{AWAITING_MODEL_REF}","credential_ref":"{credential_ref}","messages":[{{"role":"user","content":"hi"}}]}}"#
    );
    outcome_with(runner, &body)
}

#[test]
fn a_live_grant_reaches_a_provider_that_awaits_a_credential_and_resolves_its_model_from_the_row() {
    let runner = serving_deepseek_with_acme_awaiting();
    let (out, _) = outcome(
        &runner,
        AWAITING_MODEL_REF,
        r#"[{"role":"user","content":"hi"}]"#,
    );
    assert_eq!(refusal_code(&out), CODE_CREDENTIAL_MISSING);
    let reference = runner.grants.bind("acme", "sk-granted".into(), i64::MAX);
    let (out, launch) = create_awaiting(&runner, &reference);
    assert_eq!(kinds(&out), ["inference.create.response"]);
    let launch = launch.unwrap();
    assert_eq!(launch.turn.key, "sk-granted");
    assert_eq!(
        (
            launch.turn.model.provider.as_str(),
            launch.turn.model.api.as_str(),
            launch.turn.model.id.as_str()
        ),
        ("acme", "anthropic-messages", "acme-large")
    );
    assert_eq!(
        launch.turn.model.base_url.as_deref(),
        Some("https://acme.test")
    );
    assert_eq!(launch.turn.model.max_tokens, 4_096);
}

#[test]
fn an_expired_grant_for_a_provider_that_awaits_a_credential_is_refused_credential_expired() {
    let mut runner = serving_deepseek_with_acme_awaiting();
    runner.now = Some(Arc::new(|| 2_000));
    let reference = runner.grants.bind("acme", "sk-granted".into(), 2_000);
    let (out, launch) = create_awaiting(&runner, &reference);
    assert_eq!(refusal_code(&out), CODE_CREDENTIAL_EXPIRED);
    assert!(launch.is_none());
}

#[test]
fn a_grant_for_another_provider_does_not_reach_one_that_awaits_a_credential() {
    let runner = serving_deepseek_with_acme_awaiting();
    let reference = runner
        .grants
        .bind("deepseek", "sk-granted".into(), i64::MAX);
    let (out, launch) = create_awaiting(&runner, &reference);
    assert_eq!(refusal_code(&out), CODE_CREDENTIAL_MISSING);
    assert!(launch.is_none());
}

fn create_for(
    runner: &Runner,
    model_ref: &str,
    credential_ref: &str,
) -> (Vec<Envelope>, Option<Launch>) {
    let body = format!(
        r#"{{"model_ref":"{model_ref}","credential_ref":"{credential_ref}","messages":[{{"role":"user","content":"hi"}}]}}"#
    );
    outcome_with(runner, &body)
}

#[test]
fn an_expired_grant_is_refused_credential_expired_for_a_provider_with_no_fixed_endpoint() {
    let mut runner = serving_deepseek();
    runner.catalog.providers.push(Provider {
        id: "relay".into(),
        auth: vec!["api_key".into()],
        wires: vec!["anthropic-messages".into()],
        ..Provider::default()
    });
    runner.now = Some(Arc::new(|| 2_000));
    let reference = runner.grants.bind("relay", "sk-granted".into(), 2_000);
    let (out, launch) = create_for(&runner, "relay/anthropic-messages@m", &reference);
    assert_eq!(refusal_code(&out), CODE_CREDENTIAL_EXPIRED);
    assert!(launch.is_none());
}

#[test]
fn a_grant_for_a_provider_that_awaits_a_credential_resolves_the_wire_its_model_ref_names() {
    let mut runner = serving_deepseek();
    runner.catalog.providers.push(Provider {
        id: "duo".into(),
        auth: vec!["api_key".into()],
        wires: vec!["openai-completions".into(), "anthropic-messages".into()],
        endpoints: vec![
            Endpoint {
                wire: "openai-completions".into(),
                base_url: "https://duo.test/openai".into(),
                ..Endpoint::default()
            },
            Endpoint {
                wire: "anthropic-messages".into(),
                base_url: "https://duo.test/anthropic".into(),
                ..Endpoint::default()
            },
        ],
        ..Provider::default()
    });
    let reference = runner.grants.bind("duo", "sk-granted".into(), i64::MAX);
    let (out, launch) = create_for(&runner, "duo/anthropic-messages@duo-large", &reference);
    assert_eq!(kinds(&out), ["inference.create.response"]);
    let model = launch.unwrap().turn.model;
    assert_eq!(model.api, "anthropic-messages");
    assert_eq!(
        model.base_url.as_deref(),
        Some("https://duo.test/anthropic")
    );
}
