use std::collections::BTreeMap;

use oxap_provider_catalog::{
    global_base_url, models_url_for_base, overridden_wire, served_by_catalog_loader, Catalog,
    Endpoint, EnvironmentValue, HeaderValue, MissingHeader, Provider, CATALOG_LOADER_ROWS,
    GLOBAL_BASE_URL_ENV,
};
use serde::Deserialize;

const PINNED: &str = include_str!("../../../providers/resolved_urls.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pinned {
    endpoints: Vec<PinnedRow>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinnedRow {
    id: String,
    wire: String,
    #[serde(default)]
    region: String,
    base_url: String,
    #[serde(default)]
    models_url: String,
    #[serde(default)]
    request_url: String,
}

fn held() -> &'static Catalog {
    Catalog::embedded()
}

fn env(pairs: &[(&str, &str)]) -> Vec<EnvironmentValue> {
    pairs
        .iter()
        .map(|(name, value)| EnvironmentValue::new(*name, *value))
        .collect()
}

fn endpoint(wire: &str, base_url: &str, region: &str, carries_version: bool) -> Endpoint {
    Endpoint {
        wire: wire.into(),
        base_url: base_url.into(),
        region: region.into(),
        carries_version,
        ..Endpoint::default()
    }
}

#[test]
fn every_url_the_shared_file_pins_resolves_the_same() {
    let pinned: Pinned = serde_json::from_str(PINNED).unwrap();
    assert!(!pinned.endpoints.is_empty());
    let mut checked_models = 0;
    for row in &pinned.endpoints {
        let request = held().request_url(&row.id, &row.wire, &row.region);
        assert_eq!(
            request.unwrap_or_default(),
            row.request_url,
            "{} {}",
            row.id,
            row.wire
        );
        let first = pinned
            .endpoints
            .iter()
            .find(|other| other.id == row.id && other.region == row.region)
            .unwrap();
        if first.base_url == row.base_url {
            let models = held().models_url(&row.id, &row.region);
            assert_eq!(models.unwrap_or_default(), row.models_url, "{}", row.id);
            checked_models += 1;
        }
    }
    assert!(checked_models > 0);
}

#[test]
fn a_request_url_is_the_base_and_its_wire_path() {
    let catalog = Catalog {
        providers: vec![Provider {
            id: "row".into(),
            models_path: "/models".into(),
            endpoints: vec![
                endpoint(
                    "openai-completions",
                    "https://api.example.com/coding/v4",
                    "versioned",
                    true,
                ),
                endpoint(
                    "anthropic-messages",
                    "https://api.example.com/anthropic/v1",
                    "messages",
                    true,
                ),
                endpoint(
                    "openai-completions",
                    "https://api.example.com",
                    "bare",
                    false,
                ),
                endpoint(
                    "openai-completions",
                    "https://api.example.com/v1/",
                    "trailing",
                    true,
                ),
                endpoint(
                    "openai-completions",
                    "https://api.example.com/v1/openai",
                    "rooted",
                    true,
                ),
                endpoint("ollama", "http://localhost:11434", "local", false),
                endpoint(
                    "openai-responses",
                    "https://api.example.com",
                    "responses",
                    false,
                ),
            ],
            ..Provider::default()
        }],
    };
    for (region, wire, request, models) in [
        (
            "versioned",
            "openai-completions",
            "https://api.example.com/coding/v4/chat/completions",
            "https://api.example.com/coding/v4/models",
        ),
        (
            "messages",
            "anthropic-messages",
            "https://api.example.com/anthropic/v1/messages",
            "https://api.example.com/anthropic/v1/models",
        ),
        (
            "bare",
            "openai-completions",
            "https://api.example.com/v1/chat/completions",
            "https://api.example.com/models",
        ),
        (
            "trailing",
            "openai-completions",
            "https://api.example.com/v1/chat/completions",
            "https://api.example.com/v1/models",
        ),
        (
            "rooted",
            "openai-completions",
            "https://api.example.com/v1/openai/chat/completions",
            "https://api.example.com/v1/openai/models",
        ),
        (
            "local",
            "ollama",
            "http://localhost:11434/api/chat",
            "http://localhost:11434/models",
        ),
        (
            "responses",
            "openai-responses",
            "https://api.example.com/v1/responses",
            "https://api.example.com/models",
        ),
    ] {
        assert_eq!(
            catalog.request_url("row", wire, region).as_deref(),
            Some(request),
            "{region}"
        );
        assert_eq!(
            catalog.models_url("row", region).as_deref(),
            Some(models),
            "{region}"
        );
    }
}

#[test]
fn models_url_and_request_url_resolve_nothing_the_catalog_does_not_hold() {
    for (id, wire, region) in [
        ("ollama", "ollama", ""),
        ("github-copilot", "openai-completions", ""),
        ("azure", "openai-responses", ""),
        ("google", "google-generative-ai", ""),
        ("kimi", "openai-completions", ""),
        ("kimi", "openai-completions", "mars"),
        ("openai", "no-such-wire", ""),
        ("no-such-provider", "openai-completions", ""),
    ] {
        assert_eq!(
            held().request_url(id, wire, region),
            None,
            "{id} {wire} {region}"
        );
        if wire != "no-such-wire" {
            assert_eq!(held().models_url(id, region), None, "{id} {region}");
        }
    }
    assert_eq!(
        held()
            .request_url("kimi", "openai-completions", "china")
            .as_deref(),
        Some("https://api.kimi.com/coding/v1/chat/completions")
    );
    assert_eq!(
        held().models_url("kimi", "global").as_deref(),
        Some("https://api.kimi.ai/coding/v1/models")
    );
}

#[test]
fn carries_version_reads_the_rows_own_endpoint_and_nothing_else() {
    assert!(held().carries_version("openrouter", "https://openrouter.ai/api/v1"));
    assert!(held().carries_version("openrouter", "https://openrouter.ai/api/v1/"));
    assert!(held().carries_version("deepinfra", "https://api.deepinfra.com/v1/openai"));
    for id in ["deepseek", "kimi", "ollama", "no-such-provider"] {
        assert!(
            !held().carries_version(id, "https://api.openai.com/v1"),
            "{id}"
        );
    }
    assert!(!held().carries_version("openrouter", "https://proxy.example/api/v1"));
}

#[test]
fn a_listing_under_an_override_stays_under_the_version() {
    let overridden = "https://proxy.example";
    for id in [
        "openrouter",
        "vercel",
        "zenmux",
        "opencode-zen",
        "deepinfra",
        "deepseek",
        "anthropic",
    ] {
        let first = &held().endpoints(id)[0];
        let listing = models_url_for_base(
            overridden,
            held().models_endpoint(id),
            first.carries_version,
            true,
        );
        assert!(
            listing.starts_with("https://proxy.example/v1/"),
            "{id}: {listing}"
        );
        assert_eq!(listing.matches("v1").count(), 1, "{id}: {listing}");
    }
    assert_eq!(
        models_url_for_base("https://openrouter.ai/api/v1/", "/models", true, false),
        "https://openrouter.ai/api/v1/models"
    );
    assert_eq!(
        models_url_for_base("http://host:8000/v1", "/models", false, true),
        "http://host:8000/v1/models"
    );
}

#[test]
fn loader_order_puts_every_coding_plan_first_in_catalog_order() {
    let ordered = held().loader_order();
    assert_eq!(ordered.len(), CATALOG_LOADER_ROWS.len());
    let served = |plan: bool| {
        held()
            .providers
            .iter()
            .filter(|row| {
                served_by_catalog_loader(&row.id) && (row.offering == "coding_plan") == plan
            })
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>()
    };
    let (plans, rest) = (served(true), served(false));
    assert!(!plans.is_empty() && !rest.is_empty());
    assert_eq!(ordered, [plans, rest].concat());
}

#[test]
fn resolve_region_reads_the_rows_region_variable() {
    let name = held().region_env("kimi");
    for (value, want) in [
        ("", "china"),
        ("moonshot", "global"),
        (" GLOBAL ", "global"),
        ("cn", "china"),
        ("mars", "china"),
    ] {
        assert_eq!(
            held().resolve_region(&env(&[(name, value)]), "kimi"),
            want,
            "{value:?}"
        );
    }
    assert_eq!(held().resolve_region(&[], "deepseek"), "");
}

#[test]
fn only_deepseek_moves_wire_on_a_base_override() {
    for row in &held().providers {
        let moved = overridden_wire(&row.id);
        if row.id == "deepseek" {
            assert_eq!(moved, "openai-completions");
            assert!(row.wires.iter().any(|wire| wire == moved));
        } else {
            assert_eq!(moved, "", "{}", row.id);
        }
    }
}

#[test]
fn the_global_base_url_reads_only_its_own_variable() {
    assert_eq!(GLOBAL_BASE_URL_ENV, "OXAP_BASE_URL");
    assert_eq!(
        global_base_url(&env(&[(GLOBAL_BASE_URL_ENV, "http://127.0.0.1:9")])),
        "http://127.0.0.1:9"
    );
    assert_eq!(
        global_base_url(&env(&[("BASE_URL", "http://127.0.0.1:9")])),
        ""
    );
}

#[test]
fn headers_resolve_literals_and_refuse_a_missing_variable() {
    let held_headers = held().resolve_headers(&[], "command-code").unwrap();
    assert_eq!(held_headers.get("x-cmd-zdr").map(String::as_str), Some("1"));
    assert!(held()
        .resolve_headers(&[], "no-such-provider")
        .unwrap()
        .is_empty());

    let catalog = Catalog {
        providers: vec![Provider {
            id: "row".into(),
            headers: BTreeMap::from([
                ("x-literal".into(), HeaderValue::Literal("fixed".into())),
                (
                    "x-env".into(),
                    HeaderValue::Environment {
                        env: "ROW_HEADER".into(),
                    },
                ),
            ]),
            ..Provider::default()
        }],
    };
    let resolved = catalog
        .resolve_headers(&env(&[("ROW_HEADER", "given")]), "row")
        .unwrap();
    assert_eq!(
        resolved,
        BTreeMap::from([
            ("x-env".into(), "given".into()),
            ("x-literal".into(), "fixed".into())
        ])
    );
    assert_eq!(
        catalog.resolve_headers(&env(&[("ROW_HEADER", "")]), "row"),
        Err(MissingHeader)
    );
    assert_eq!(catalog.resolve_headers(&[], "row"), Err(MissingHeader));
}
