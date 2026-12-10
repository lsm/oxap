use std::collections::HashMap;

use oxap_provider::{
    anthropic_thinking_for_level, build_anthropic_headers, AnthropicOptions, BETA_FLAGS_OAUTH,
    BETA_FLAGS_PLAIN, OAUTH_USER_AGENT,
};

fn headers(key: &str) -> Vec<(String, String)> {
    build_anthropic_headers(key, &[])
}

fn values(headers: &[(String, String)], name: &str) -> Vec<String> {
    headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
        .collect()
}

#[test]
fn an_ordinary_key_goes_out_as_x_api_key_and_not_as_a_bearer() {
    let out = headers("sk-ant-ordinary");
    assert_eq!(values(&out, "x-api-key"), ["sk-ant-ordinary"]);
    assert!(values(&out, "authorization").is_empty());
    assert_eq!(values(&out, "anthropic-beta"), [BETA_FLAGS_PLAIN]);
}

#[test]
fn an_oauth_key_switches_to_bearer_and_adds_its_own_headers() {
    let out = headers("sk-ant-oat01-abc");
    assert_eq!(
        out[..5],
        [
            ("authorization".into(), "Bearer sk-ant-oat01-abc".into()),
            ("anthropic-beta".into(), BETA_FLAGS_OAUTH.into()),
            (
                "anthropic-dangerous-direct-browser-access".into(),
                "true".into()
            ),
            ("user-agent".into(), OAUTH_USER_AGENT.into()),
            ("x-app".into(), "cli".into()),
        ]
    );
    assert!(values(&out, "x-api-key").is_empty());
}

#[test]
fn an_empty_key_sends_no_key_but_still_the_beta_header() {
    let out = headers("");
    assert_eq!(values(&out, "anthropic-beta"), [BETA_FLAGS_PLAIN]);
    assert!(values(&out, "x-api-key").is_empty());
    assert!(values(&out, "authorization").is_empty());
}

#[test]
fn the_version_and_content_type_are_always_present() {
    for key in ["", "sk-ant-ordinary", "sk-ant-oat01"] {
        let out = headers(key);
        assert_eq!(values(&out, "anthropic-version"), ["2023-06-01"], "{key}");
        assert_eq!(values(&out, "content-type"), ["application/json"], "{key}");
    }
}

#[test]
fn a_model_header_cannot_displace_one_the_client_already_set() {
    let extra = [
        ("User-Agent".to_string(), "mine/1.0".to_string()),
        ("anthropic-beta".into(), "only-mine".into()),
        ("x-custom".into(), "kept".into()),
    ];
    let out = build_anthropic_headers("sk-ant-oat01", &extra);
    assert_eq!(values(&out, "user-agent"), [OAUTH_USER_AGENT]);
    assert_eq!(values(&out, "anthropic-beta"), [BETA_FLAGS_OAUTH]);
    assert_eq!(out.last(), Some(&("x-custom".into(), "kept".into())));
}

#[test]
fn off_and_empty_levels_disable_thinking() {
    let budgets = HashMap::from([("off".to_string(), 99)]);
    assert_eq!(
        anthropic_thinking_for_level("off", &budgets),
        AnthropicOptions::default()
    );
    assert_eq!(
        anthropic_thinking_for_level("", &HashMap::new()),
        AnthropicOptions::default()
    );
}

#[test]
fn each_level_maps_to_an_effort_and_a_default_budget() {
    let cases = [
        ("minimal", "low", 256),
        ("low", "low", 512),
        ("medium", "medium", 1024),
        ("high", "high", 2048),
        ("xhigh", "max", 4096),
        ("max", "max", 8192),
    ];
    for (level, effort, budget) in cases {
        let options = anthropic_thinking_for_level(level, &HashMap::new());
        assert!(options.thinking_enabled, "{level}");
        assert_eq!(options.thinking_effort, effort, "{level}");
        assert_eq!(options.thinking_level, level);
        assert_eq!(options.thinking_budget_tokens, Some(budget), "{level}");
    }
}

#[test]
fn a_configured_budget_wins_over_the_default() {
    let budgets = HashMap::from([("high".to_string(), 99)]);
    let options = anthropic_thinking_for_level("high", &budgets);
    assert_eq!(options.thinking_budget_tokens, Some(99));
}

#[test]
fn an_unknown_level_thinks_at_low_effort_with_no_budget() {
    let options = anthropic_thinking_for_level("ultra", &HashMap::new());
    assert!(options.thinking_enabled);
    assert_eq!(options.thinking_effort, "low");
    assert_eq!(options.thinking_budget_tokens, None);
    let zero = HashMap::from([("medium".to_string(), 0)]);
    assert_eq!(
        anthropic_thinking_for_level("medium", &zero).thinking_budget_tokens,
        None
    );
}
