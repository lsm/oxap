use oxap_provider::custom::{parse, Config, ConfigError};
use oxap_provider::{DiscoveredModel, ThinkingFormat};
use oxap_provider_catalog::{Catalog, EnvironmentValue, HeaderValue, StoredCredential};
use serde_json::{json, Value};

fn parsed(providers: Value) -> Result<Vec<oxap_provider::custom::CustomProvider>, ConfigError> {
    configured(json!({"providers": providers})).map(|config| config.providers)
}

fn configured(root: Value) -> Result<Config, ConfigError> {
    let environment = [EnvironmentValue::new("TENANT", "acme")];
    parse(&root.to_string(), Catalog::embedded(), &environment)
}

#[test]
fn a_provider_file_the_zig_loader_refuses_is_refused_whole() {
    let base = "http://127.0.0.1:1";
    let cases = [
        (json!({}), ConfigError::InvalidConfig),
        (json!([{"base_url": base}]), ConfigError::MissingProviderId),
        (
            json!([{"id": "a b", "base_url": base}]),
            ConfigError::InvalidProviderId,
        ),
        (
            json!([{"id": "openai", "base_url": base}]),
            ConfigError::ReservedProviderId,
        ),
        (
            json!([{"id": "opencode", "base_url": base}]),
            ConfigError::ReservedProviderId,
        ),
        (
            json!([{"id": "a", "base_url": base}, {"id": "a", "base_url": base}]),
            ConfigError::DuplicateProviderId,
        ),
        (
            json!([{"id": "a", "base_url": "/v1"}]),
            ConfigError::MissingBaseUrl,
        ),
        (
            json!([{"id": "a", "base_url": "not a url"}]),
            ConfigError::InvalidBaseUrl,
        ),
        (
            json!([{"id": "a", "base_url": "http://user:secret@127.0.0.1:1"}]),
            ConfigError::InvalidBaseUrl,
        ),
        (
            json!([{"id": "a", "base_url": "http://127.0.0.1:1/api?token=secret"}]),
            ConfigError::InvalidBaseUrl,
        ),
        (
            json!([{"id": "a", "base_url": "http://127.0.0.1:1/api#secret"}]),
            ConfigError::InvalidBaseUrl,
        ),
        (
            json!([{"id": "a", "base_url": base, "api": "ollama"}]),
            ConfigError::UnsupportedApi,
        ),
        (
            json!([{"id": "a", "base_url": base, "auth": "key"}]),
            ConfigError::InvalidAuthMode,
        ),
        (
            json!([{"id": "a", "base_url": base, "auth": {"env": ""}}]),
            ConfigError::InvalidAuthMode,
        ),
        (
            json!([{"id": "a", "base_url": base, "headers": {"X": 1}}]),
            ConfigError::InvalidHeaderEnvironment,
        ),
        (
            json!([{"id": "a", "base_url": base, "headers": {"X": {"env": "UNSET"}}}]),
            ConfigError::MissingHeaderEnvironment,
        ),
        (
            json!([{"id": "a", "base_url": base, "models": [{"name": "x"}]}]),
            ConfigError::InvalidConfig,
        ),
    ];
    for (providers, expected) in cases {
        assert_eq!(
            parsed(providers.clone()).err(),
            Some(expected),
            "{providers}"
        );
    }
}

#[test]
fn a_declared_provider_lists_its_models_with_the_limits_and_wire_it_states() {
    let providers = parsed(json!([
        {"id": "gw", "base_url": "https://gw.test/api/v1/", "auth": "none", "reasoning": true,
         "max_tokens": 4000, "headers": {"X-Tenant": {"env": "TENANT"}},
         "capabilities": {"max_tokens_field": "max_tokens", "thinking_format": "qwen"},
         "models": ["", "plain", {"id": "big", "name": "Big", "context_window": 200000}]},
        {"id": "kept", "base_url": "https://kept.test/v1", "carries_version": true,
         "api": "anthropic-messages"},
    ]))
    .unwrap();
    let gw = &providers[0];
    let declared = gw.models(None);
    let ids: Vec<_> = declared
        .iter()
        .map(|listed| listed.model.id.as_str())
        .collect();
    assert_eq!(ids, ["plain", "big"]);
    let big = &declared[1];
    assert_eq!((big.name.as_str(), big.context_window), ("Big", 200_000));
    assert_eq!(declared[0].context_window, 128_000);
    assert_eq!(big.model.max_tokens, 4000);
    assert_eq!(big.model.base_url.as_deref(), Some("https://gw.test/api"));
    assert!(big.model.allows_anonymous && big.model.reasoning);
    let compat = big.model.compat.clone().unwrap();
    assert_eq!(compat.max_tokens_field.as_deref(), Some("max_tokens"));
    assert_eq!(compat.thinking_format, Some(ThinkingFormat::Qwen));
    assert_eq!(gw.row.auth, ["none"]);

    let kept = &providers[1];
    assert!(kept.models(None).is_empty());
    assert_eq!(kept.row.endpoints[0].base_url, "https://kept.test/v1");
    assert!(kept.row.endpoints[0].carries_version);
    assert_eq!(kept.row.wires, ["anthropic-messages"]);
}

#[test]
fn a_listing_is_narrowed_to_the_declared_models_and_fills_the_limits_they_leave_unset() {
    let providers = parsed(json!([
        {"id": "gw", "base_url": "https://gw.test", "max_tokens": 4000,
         "models": [{"id": "big", "name": "Big", "context_window": 200000}]},
        {"id": "open", "base_url": "https://open.test", "max_tokens": 4000},
    ]))
    .unwrap();
    let found = [
        DiscoveredModel {
            id: "big".into(),
            name: "Listed".into(),
            context_window: 1000,
            max_tokens: 2000,
            image_input: Some(true),
            ..DiscoveredModel::default()
        },
        DiscoveredModel {
            id: "other".into(),
            ..DiscoveredModel::default()
        },
    ];
    let narrowed = providers[0].models(Some(&found));
    assert_eq!(narrowed.len(), 1);
    let big = &narrowed[0];
    assert_eq!((big.name.as_str(), big.context_window), ("Big", 200_000));
    assert_eq!(big.model.max_tokens, 2000);
    assert!(big.image_input && big.discovered);

    let open = providers[1].models(Some(&found));
    let shaped: Vec<_> = open
        .iter()
        .map(|listed| {
            (
                listed.name.as_str(),
                listed.context_window,
                listed.model.max_tokens,
            )
        })
        .collect();
    assert_eq!(shaped, [("big", 1000, 2000), ("other", 128_000, 4000)]);
}

#[test]
fn an_overrides_row_the_zig_loader_refuses_is_refused_whole() {
    let base = "https://proxy.test/api";
    let cases = [
        (json!({"id": "openrouter"}), ConfigError::InvalidConfig),
        (json!([{"base_url": base}]), ConfigError::MissingProviderId),
        (json!([{"id": 7}]), ConfigError::WrongTypedOverrideMember),
        (json!([{"id": "nowhere"}]), ConfigError::UnknownProviderId),
        (
            json!([{"id": "github-copilot"}]),
            ConfigError::UnsupportedOverrideRow,
        ),
        (
            json!([{"id": "openrouter"}, {"id": "openrouter"}]),
            ConfigError::DuplicateOverride,
        ),
        (
            json!([{"id": "openrouter", "api": "openai-completions"}]),
            ConfigError::ForbiddenOverrideMember,
        ),
        (
            json!([{"id": "openrouter", "colour": "red"}]),
            ConfigError::ForbiddenOverrideMember,
        ),
        (
            json!([{"id": "openrouter", "forwards_credential": "yes"}]),
            ConfigError::WrongTypedOverrideMember,
        ),
        (
            json!([{"id": "openrouter", "headers": []}]),
            ConfigError::WrongTypedOverrideMember,
        ),
        (
            json!([{"id": "openrouter", "models": {}}]),
            ConfigError::WrongTypedOverrideMember,
        ),
        (
            json!([{"id": "openrouter", "base_url": "/v1"}]),
            ConfigError::MissingBaseUrl,
        ),
        (
            json!([{"id": "openrouter", "base_url": "https://user:secret@proxy.test"}]),
            ConfigError::InvalidBaseUrl,
        ),
        (
            json!([{"id": "openrouter", "headers": {"X": {"env": "UNSET"}}}]),
            ConfigError::MissingHeaderEnvironment,
        ),
    ];
    for (overrides, expected) in cases {
        let refused = configured(json!({"overrides": overrides})).err();
        assert_eq!(refused, Some(expected), "{overrides}");
    }
}

#[test]
fn an_override_moves_a_catalogued_row_and_withholds_its_stored_key_unless_told_to_forward_it() {
    let stored = StoredCredential {
        api_key: Some("fixture-stored-key".into()),
        oauth_access: None,
    };
    let moved = |overrides: Value, environment: &[EnvironmentValue]| {
        let config = configured(json!({"overrides": overrides})).unwrap();
        let mut catalog = Catalog::embedded().clone();
        let applied = config.overrides[0].apply(&mut catalog, environment);
        (applied, catalog)
    };
    let urls = |overrides: Value| {
        let (_, catalog) = moved(overrides, &[]);
        let listing = catalog.models_url("openrouter", "").unwrap();
        let request = catalog.request_url("openrouter", "openai-completions", "");
        (listing, request.unwrap())
    };
    let row = |overrides: Value, environment: &[EnvironmentValue]| {
        let (applied, catalog) = moved(overrides, environment);
        let keyed = catalog.lookup_credential(&[], Some(&stored), "openrouter");
        (
            applied,
            catalog.provider("openrouter").unwrap().clone(),
            keyed,
        )
    };
    let moved_row = || {
        json!([{"id": "openrouter", "base_url": "https://proxy.test/api/v1/",
                "headers": {"X-Tenant": {"env": "TENANT"}},
                "models": [{"id": "local", "name": "Local Model"}]}])
    };
    let (applied, held, keyed) = row(moved_row(), &[]);
    assert!(applied && keyed.is_none());
    assert_eq!(held.endpoints[0].base_url, "https://proxy.test/api");
    assert!(!held.endpoints[0].carries_version);
    let named: Vec<_> = held
        .models
        .iter()
        .map(|model| (model.id.as_str(), model.name.as_str()))
        .collect();
    assert_eq!(named, [("local", "Local Model")]);
    assert_eq!(
        urls(moved_row()),
        (
            "https://proxy.test/api/v1/models".to_owned(),
            "https://proxy.test/api/v1/chat/completions".to_owned()
        )
    );
    let stated = json!([{"id": "openrouter", "base_url": "https://proxy.test/api/v1",
                         "carries_version": true}]);
    assert_eq!(urls(stated).0, "https://proxy.test/api/v1/models");
    let same_origin = json!([{"id": "openrouter", "base_url": "https://openrouter.ai/api/v1"}]);
    assert!(row(same_origin, &[]).2.is_some());
    let tenant = HeaderValue::Environment {
        env: "TENANT".into(),
    };
    assert_eq!(held.headers.get("X-Tenant"), Some(&tenant));

    let forwarded = json!([{"id": "openrouter", "base_url": "https://proxy.test/api/v1",
                            "carries_version": true, "forwards_credential": true}]);
    let (_, held, keyed) = row(forwarded, &[]);
    assert_eq!(held.endpoints[0].base_url, "https://proxy.test/api/v1");
    assert!(held.endpoints[0].carries_version && keyed.is_some());

    let catalogued = json!([{"id": "openrouter", "base_url": "https://openrouter.ai/api/v1",
                             "carries_version": true}]);
    let (_, held, keyed) = row(catalogued, &[]);
    assert!(keyed.is_some() && held.endpoints[0].carries_version);

    let elsewhere = [EnvironmentValue::new(
        "OXAP_BASE_URL",
        "https://env.test/v1",
    )];
    let (applied, held, keyed) = row(moved_row(), &elsewhere);
    assert!(!applied && keyed.is_some() && held.headers.is_empty());
    assert_eq!(held.endpoints[0].base_url, "https://openrouter.ai/api/v1");
}

#[test]
fn a_deepseek_override_lists_and_runs_through_the_endpoint_it_moves() {
    let overrides = json!([{"id": "deepseek", "base_url": "https://proxy.test"}]);
    let config = configured(json!({"overrides": overrides})).unwrap();
    let mut catalog = Catalog::embedded().clone();
    assert!(config.overrides[0].apply(&mut catalog, &[]));
    let listing = catalog.models_url("deepseek", "").unwrap();
    assert_eq!(listing, "https://proxy.test/v1/models");
    let request = catalog.request_url("deepseek", "openai-completions", "");
    assert_eq!(request.unwrap(), "https://proxy.test/v1/chat/completions");
}
