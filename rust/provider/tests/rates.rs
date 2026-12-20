use oxap_provider::{Meter, MeterStatus, RateLimits, Reading, UsageStatus};
use oxap_validation::ProviderValidator;
use serde_json::{json, Value};

const START: i64 = 1_767_225_600_000;
const OBSERVED: &str = "2026-01-01T00:00:00.000Z";
const ANTHROPIC: [(&str, &str); 9] = [
    ("anthropic-ratelimit-requests-limit", "50"),
    ("anthropic-ratelimit-requests-remaining", "0"),
    ("anthropic-ratelimit-requests-reset", "2026-01-01T00:00:05Z"),
    ("anthropic-ratelimit-input-tokens-limit", "40000"),
    ("anthropic-ratelimit-input-tokens-remaining", "39000"),
    ("anthropic-ratelimit-output-tokens-remaining", "7000"),
    ("anthropic-ratelimit-output-tokens-limit", "-5"),
    (
        "anthropic-ratelimit-output-tokens-reset",
        "2026-02-30T00:00:00Z",
    ),
    ("anthropic-ratelimit-tokens-remaining", "46000"),
];
const OPENAI: [(&str, &str); 6] = [
    ("X-RateLimit-Limit-Requests", "60"),
    ("x-ratelimit-remaining-requests", "59"),
    ("x-ratelimit-reset-requests", "1s500ms"),
    ("x-ratelimit-limit-tokens", "150000"),
    ("x-ratelimit-remaining-tokens", "149984"),
    ("x-ratelimit-reset-tokens", "1m2s"),
];

fn empty(id: &str, usage_status: UsageStatus) -> Reading {
    Reading {
        provider_id: id.into(),
        usage_status,
        meters: vec![],
    }
}

fn read(rates: &RateLimits, id: &str, key: &str, elapsed: i64) -> Reading {
    rates.merge(empty(id, UsageStatus::Unavailable), key, START + elapsed)
}

fn diagnostics(reading: &Reading) -> Vec<String> {
    let envelope = |kind: &str, id: &str, payload: Value| json!({"protocol": "oxap", "version": "0.2", "profile": "oxap.model-provider-core", "type": kind, "id": id, "payload": payload});
    let mut response = envelope(
        "provider.usage.response",
        "r",
        json!({"providers": [reading]}),
    );
    response["in_reply_to"] = json!("q");
    let request = json!({"provider_id": reading.provider_id});
    let trace = json!([envelope("provider.usage.request", "q", request), response]).to_string();
    ProviderValidator::new()
        .unwrap()
        .validate(trace.as_bytes(), "usage")
        .diagnostics
        .iter()
        .map(|d| format!("{} {}", d.phase.as_str(), d.code))
        .collect()
}

#[test]
fn response_headers_become_rate_meters_with_their_resets() {
    let rates = RateLimits::default();
    rates.observe("anthropic", "first", ANTHROPIC, START);
    rates.observe("openai", "first", OPENAI, START);
    let meter = |id: &str, unit: &str, status: &str, members: Value| {
        let mut meter = json!({"id": id, "kind": "rate", "unit": unit, "status": status, "source": "headers", "observed_at": OBSERVED, "stale": false});
        let held = meter.as_object_mut().unwrap();
        held.extend(members.as_object().unwrap().clone());
        meter
    };
    let anthropic = read(&rates, "anthropic", "first", 0);
    assert_eq!(anthropic.usage_status, UsageStatus::Ok);
    assert_eq!(
        json!(anthropic.meters),
        json!([
            meter(
                "requests",
                "requests",
                "exhausted",
                json!({"limit": "50", "remaining": "0", "resets_at": "2026-01-01T00:00:05.000Z"})
            ),
            meter(
                "input_tokens",
                "tokens",
                "ok",
                json!({"limit": "40000", "remaining": "39000"})
            ),
            meter(
                "output_tokens",
                "tokens",
                "ok",
                json!({"remaining": "7000"})
            ),
        ])
    );
    let openai = read(&rates, "openai", "first", 0);
    assert_eq!(
        json!(openai.meters),
        json!([
            meter(
                "requests",
                "requests",
                "ok",
                json!({"limit": "60", "remaining": "59", "resets_at": "2026-01-01T00:00:01.500Z"})
            ),
            meter(
                "tokens",
                "tokens",
                "ok",
                json!({"limit": "150000", "remaining": "149984", "resets_at": "2026-01-01T00:01:02.000Z"})
            ),
        ])
    );
    for reading in [&anthropic, &openai] {
        assert_eq!(diagnostics(reading), Vec::<String>::new());
    }
}

#[test]
fn each_meter_leaves_at_its_reset_or_a_minute_after_it_was_observed() {
    let rates = RateLimits::default();
    rates.observe("anthropic", "first", ANTHROPIC, START);
    rates.observe("openai", "first", OPENAI, START);
    for (elapsed, anthropic, openai) in [
        (0, 3, 2),
        (1_499, 3, 2),
        (1_500, 3, 1),
        (4_999, 3, 1),
        (5_000, 2, 1),
        (59_999, 2, 1),
        (60_000, 0, 1),
        (62_000, 0, 0),
    ] {
        for (id, count) in [("anthropic", anthropic), ("openai", openai)] {
            let reading = read(&rates, id, "first", elapsed);
            let status = if count == 0 {
                UsageStatus::Unavailable
            } else {
                UsageStatus::Ok
            };
            assert_eq!(
                (reading.usage_status, reading.meters.len()),
                (status, count),
                "{id} +{elapsed}ms"
            );
        }
    }
}

#[test]
fn a_meter_belongs_to_one_provider_and_credential() {
    let rates = RateLimits::default();
    rates.observe("openai", "first", OPENAI, START);
    for (id, key) in [("openai", "second"), ("openrouter", "first")] {
        assert_eq!(
            read(&rates, id, key, 0),
            empty(id, UsageStatus::Unavailable)
        );
    }
}

#[test]
fn an_older_answer_or_one_without_amounts_leaves_the_meter_alone() {
    let rates = RateLimits::default();
    let remaining = |value| [("x-ratelimit-remaining-tokens", value)];
    let held = || {
        read(&rates, "openai", "first", 1_000).meters[0]
            .remaining
            .clone()
    };
    rates.observe("openai", "first", remaining("10"), START + 1_000);
    rates.observe("openai", "first", remaining("20"), START);
    assert_eq!(held().as_deref(), Some("10"));
    for value in ["", "+5", "-5", "1.5", "18446744073709551616"] {
        rates.observe("openai", "first", remaining(value), START + 1_000);
        assert_eq!(held().as_deref(), Some("10"), "{value}");
    }
    rates.observe("openai", "first", remaining("007"), START + 1_000);
    assert_eq!(held().as_deref(), Some("7"));
}

#[test]
fn rates_join_the_endpoint_meters_and_share_their_staleness() {
    let rates = RateLimits::default();
    rates.observe("openrouter", "first", OPENAI, START);
    for (status, stale) in [(UsageStatus::Ok, false), (UsageStatus::Error, true)] {
        let spend = Meter {
            id: "key".into(),
            kind: "spend",
            unit: "usd",
            used: None,
            limit: None,
            remaining: None,
            used_percent: None,
            resets_at: None,
            status: MeterStatus::Ok,
            source: "endpoint",
            observed_at: OBSERVED.into(),
            stale,
        };
        let reading = Reading {
            meters: vec![spend],
            ..empty("openrouter", status)
        };
        let merged = rates.merge(reading, "first", START);
        assert_eq!(merged.usage_status, status);
        let shown: Vec<_> = merged.meters.iter().map(|m| (m.kind, m.stale)).collect();
        assert_eq!(shown, [("spend", stale), ("rate", stale), ("rate", stale)]);
        assert_eq!(diagnostics(&merged), Vec::<String>::new());
    }
}

#[test]
fn a_reset_is_read_only_when_it_is_a_real_time_or_duration() {
    let reset = |name: &str, value: &str| {
        let rates = RateLimits::default();
        let remaining = name.replace("reset", "remaining");
        rates.observe(
            "openai",
            "first",
            [(remaining.as_str(), "1"), (name, value)],
            START,
        );
        read(&rates, "openai", "first", 0).meters[0]
            .resets_at
            .clone()
    };
    for (value, expected) in [
        ("2026-01-01T00:00:05.1239Z", "2026-01-01T00:00:05.123Z"),
        ("2026-01-01T05:30:05+05:30", "2026-01-01T00:00:05.000Z"),
        ("2025-12-31T19:00:05.5-05:00", "2026-01-01T00:00:05.500Z"),
    ] {
        let read = reset("anthropic-ratelimit-requests-reset", value);
        assert_eq!(read.as_deref(), Some(expected), "{value}");
    }
    for value in [
        "",
        "5s",
        "2026-01-01",
        "2026-01-01T00:00:05",
        "2026-01-01 00:00:05Z",
        "2026-01-01T00:00:60Z",
        "2026-01-01T00:00:05.Z",
        "2026-01-01T00:00:05ZZ",
        "2026-01-01T00:00:05+24:00",
        "2026-01-01T00:00:05+0000",
        "2026-13-01T00:00:05Z",
        "2026-01-01T00:00:0\u{e9}Z",
    ] {
        let read = reset("anthropic-ratelimit-requests-reset", value);
        assert_eq!(read, None, "{value}");
    }
    for (value, expected) in [
        ("6m0s", "2026-01-01T00:06:00.000Z"),
        ("1d2h", "2026-01-02T02:00:00.000Z"),
        ("17.6ms", "2026-01-01T00:00:00.018Z"),
    ] {
        let read = reset("x-ratelimit-reset-requests", value);
        assert_eq!(read.as_deref(), Some(expected), "{value}");
    }
    for value in [
        "",
        "5",
        "s",
        "1.2.3s",
        "5s ",
        "-5s",
        "5w",
        "99999999999d",
        OBSERVED,
    ] {
        let read = reset("x-ratelimit-reset-requests", value);
        assert_eq!(read, None, "{value}");
    }
}

#[test]
fn a_renewed_login_shows_its_own_limits_to_a_reader_holding_an_older_one() {
    let rates = RateLimits::default();
    let shown = |key| {
        let reading = read(&rates, "openai", key, 0);
        reading.meters.first().and_then(|m| m.remaining.clone())
    };
    for (key, remaining) in [("first", "1"), ("second", "2"), ("third", "3")] {
        let headers = [("x-ratelimit-remaining-tokens", remaining)];
        rates.observe("openai", key, headers, START);
    }
    rates.renew("openai", "first", "first");
    assert_eq!(shown("first").as_deref(), Some("1"));
    rates.renew("openai", "first", "second");
    assert_eq!(shown("first").as_deref(), Some("2"));
    for held in ["first", "second"] {
        rates.renew("openai", held, "third");
    }
    for key in ["first", "second", "third"] {
        assert_eq!(shown(key).as_deref(), Some("3"), "{key}");
    }
    rates.renew("anthropic", "third", "first");
    assert_eq!(shown("third").as_deref(), Some("3"));
}
