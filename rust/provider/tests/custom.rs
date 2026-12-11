use oxap_provider::custom::{parse, ConfigError};
use oxap_provider::{DiscoveredModel, ThinkingFormat};
use oxap_provider_catalog::{Catalog, EnvironmentValue};
use serde_json::{json, Value};

fn parsed(providers: Value) -> Result<Vec<oxap_provider::custom::CustomProvider>, ConfigError> {
    let environment = [EnvironmentValue::new("TENANT", "acme")];
    let text = json!({"providers": providers}).to_string();
    parse(&text, Catalog::embedded(), &environment)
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
