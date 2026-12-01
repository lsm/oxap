use oxap_provider::{bearer_value, resolve_api_key, MissingApiKey, Model};

fn anonymous_model(provider: &str) -> Model {
    Model {
        id: "m".into(),
        provider: provider.into(),
        allows_anonymous: true,
        base_url: Some("http://127.0.0.1:1".into()),
        ..Model::default()
    }
}

#[test]
fn the_callers_key_wins_and_an_empty_one_falls_through() {
    let model = anonymous_model("ollama");
    let from_env = |_: &str| Some("from-env".to_owned());
    assert_eq!(
        resolve_api_key(&model, "from-caller", Some(&from_env)),
        Ok("from-caller".into())
    );
    assert_eq!(
        resolve_api_key(&model, "", Some(&from_env)),
        Ok("from-env".into())
    );
}

#[test]
fn an_environment_variable_that_is_set_but_empty_is_not_an_anonymous_grant() {
    let from_env = |_: &str| Some(String::new());
    let model = Model {
        allows_anonymous: false,
        ..anonymous_model("ollama")
    };
    assert_eq!(
        resolve_api_key(&model, "", Some(&from_env)),
        Err(MissingApiKey)
    );
    assert_eq!(
        resolve_api_key(&anonymous_model("ollama"), "", Some(&from_env)),
        Ok(String::new())
    );
}

#[test]
fn the_anonymous_rule_applies_only_when_the_model_and_the_vendor_both_allow_it() {
    assert_eq!(
        resolve_api_key(&anonymous_model("ollama"), "", None),
        Ok(String::new())
    );
    for vendor in ["openai", "deepseek", "kimi", "github-copilot"] {
        assert_eq!(
            resolve_api_key(&anonymous_model(vendor), "", None),
            Err(MissingApiKey),
            "{vendor}"
        );
    }
    let not_allowed = Model {
        allows_anonymous: false,
        ..anonymous_model("ollama")
    };
    assert_eq!(resolve_api_key(&not_allowed, "", None), Err(MissingApiKey));
}

#[test]
fn a_missing_key_is_reported_with_the_spelling_zig_carries() {
    let model = Model {
        id: "m".into(),
        provider: "openai".into(),
        base_url: Some("https://api.openai.com".into()),
        ..Model::default()
    };
    let error = resolve_api_key(&model, "", None).unwrap_err();
    assert_eq!(error.to_string(), "missing api key");
}

#[test]
fn the_authorization_value_is_the_bearer_prefix_and_nothing_else() {
    assert_eq!(bearer_value("sk-abc"), "Bearer sk-abc");
    assert_eq!(bearer_value(""), "");
    assert_eq!(bearer_value("  sk-padded  "), "Bearer   sk-padded  ");
}
