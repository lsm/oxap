use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

use oxap_provider::custom;
use oxap_provider::{
    decode_opencode_go, fetch_usage, MeterStatus, Reading, UsageCache, UsageClock, UsageStatus,
};
use oxap_provider_catalog::{Catalog, EnvironmentValue, Provider};
use oxap_validation::ProviderValidator;
use serde_json::{json, Value};

const RECORDED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../.claude/skills/verify/scripts/opencode-go-usage.json"
));

fn row(id: &str) -> &'static Provider {
    Catalog::embedded().provider(id).unwrap()
}

fn clock(monotonic_millis: i64, unix_seconds: u64) -> UsageClock {
    UsageClock {
        monotonic_millis,
        unix_seconds,
    }
}

fn windows(reading: &Reading) -> Vec<(String, Option<f64>, MeterStatus, String, String, bool)> {
    reading
        .meters
        .iter()
        .map(|meter| {
            (
                meter.id.clone(),
                meter.used_percent,
                meter.status,
                meter.resets_at.clone().unwrap(),
                meter.observed_at.clone(),
                meter.stale,
            )
        })
        .collect()
}

fn validator_diagnostics(readings: &[Reading]) -> Vec<String> {
    let envelope = |kind: &str, id: &str, payload: Value| json!({"protocol": "oxap", "version": "0.2", "profile": "oxap.model-provider-core", "type": kind, "id": id, "payload": payload});
    let mut response = envelope(
        "provider.usage.response",
        "r",
        json!({"providers": readings}),
    );
    response["in_reply_to"] = json!("q");
    let trace = json!([envelope("provider.usage.request", "q", json!({})), response]).to_string();
    ProviderValidator::new()
        .unwrap()
        .validate(trace.as_bytes(), "usage")
        .diagnostics
        .iter()
        .map(|d| format!("{} {}", d.phase.as_str(), d.code))
        .collect()
}

#[test]
fn the_recorded_opencode_go_response_decodes_to_three_percent_windows() {
    let meters = decode_opencode_go(RECORDED.as_bytes()).unwrap();
    let decoded: Vec<_> = meters
        .iter()
        .map(|m| {
            (
                m.id.as_str(),
                m.kind,
                m.unit,
                m.used_percent,
                m.status,
                m.resets_at.as_deref(),
                m.source,
            )
        })
        .collect();
    assert_eq!(
        decoded,
        [
            (
                "five_hour",
                "window",
                "percent",
                Some(30.0),
                MeterStatus::Ok,
                Some("2026-11-21T15:00:00.000Z"),
                "endpoint"
            ),
            (
                "weekly",
                "window",
                "percent",
                Some(100.0),
                MeterStatus::Exhausted,
                Some("2026-11-23T00:00:00.000Z"),
                "endpoint"
            ),
            (
                "monthly",
                "window",
                "percent",
                Some(50.0),
                MeterStatus::Ok,
                Some("2026-12-01T00:00:00.000Z"),
                "endpoint"
            ),
        ]
    );
}

#[test]
fn an_opencode_go_window_out_of_range_or_off_the_calendar_is_refused() {
    let body = |percent: &str, reset: &str| {
        RECORDED
            .replace("\"percent\":50", &format!("\"percent\":{percent}"))
            .replace("2026-12-01T00:00:00.000Z", reset)
    };
    assert!(decode_opencode_go(body("50", "2026-12-01T00:00:00Z").as_bytes()).is_some());
    assert!(decode_opencode_go(body("50", "2028-02-29T23:59:59Z").as_bytes()).is_some());
    for (spelling, percent) in [("50.0", "50.0"), ("5e1", "50.0"), ("-0", "0.0")] {
        let meters = decode_opencode_go(body(spelling, "2026-12-01T00:00:00Z").as_bytes()).unwrap();
        let sent = serde_json::to_value(&meters[2]).unwrap()["used_percent"].to_string();
        assert_eq!(sent, percent, "{spelling}");
    }
    for (percent, reset) in [
        ("101", "2026-12-01T00:00:00.000Z"),
        ("-1", "2026-12-01T00:00:00.000Z"),
        ("50.5", "2026-12-01T00:00:00.000Z"),
        ("50", "2026-02-29T00:00:00.000Z"),
        ("50", "2100-02-29T00:00:00.000Z"),
        ("50", "2026-13-01T00:00:00.000Z"),
        ("50", "2026-12-00T00:00:00.000Z"),
        ("50", "2026-12-01T00:00:60.000Z"),
        ("50", "2026-12-01 00:00:00.000Z"),
        ("50", "2026-12-01T24:00:00.000Z"),
        ("50", "2026-12-01T00:00:00.000+00:00"),
        ("50", "2026-12-01T00:00:00.00Z"),
        ("50", "1969-12-31T23:59:59Z"),
    ] {
        assert_eq!(
            decode_opencode_go(body(percent, reset).as_bytes()),
            None,
            "{percent} {reset}"
        );
    }
    assert_eq!(
        decode_opencode_go(RECORDED.replace("\"monthly\"", "\"month\"").as_bytes()),
        None
    );
    assert_eq!(
        decode_opencode_go(RECORDED.replace("rate-limited", "limited").as_bytes()),
        None
    );
}

#[test]
fn the_snapshot_is_keyed_by_credential_read_once_a_minute_and_kept_stale_on_failure() {
    let row = row("opencode-go");
    let mut cache = UsageCache::default();
    let mut answers = vec![
        (200, RECORDED.to_owned()),
        (302, String::new()),
        (200, "{\"usage\":{}}".to_owned()),
        (200, RECORDED.to_owned()),
    ]
    .into_iter();
    let mut sent = Vec::new();
    let mut fetch = |url: &str, authorization: &str| {
        sent.push((url.to_owned(), authorization.to_owned()));
        let (status, body) = answers.next().unwrap();
        Ok((status, body.into_bytes()))
    };
    let first = cache.query(row, "key-one", &[], clock(0, 1_797_681_600), &mut fetch);
    let cached = cache.query(
        row,
        "key-one",
        &[],
        clock(59_999, 1_797_681_659),
        &mut fetch,
    );
    let redirected = cache.query(row, "key-two", &[], clock(1, 1_797_681_600), &mut fetch);
    let failed = cache.query(
        row,
        "key-one",
        &[],
        clock(60_000, 1_797_681_660),
        &mut fetch,
    );
    let still = cache.query(
        row,
        "key-one",
        &[],
        clock(119_999, 1_797_681_719),
        &mut fetch,
    );
    let recovered = cache.query(
        row,
        "key-one",
        &[],
        clock(120_000, 1_797_681_720),
        &mut fetch,
    );

    let url = "https://opencode.ai/inference/go/v1/usage";
    assert_eq!(
        sent,
        [
            (url.to_owned(), "Bearer key-one".to_owned()),
            (url.to_owned(), "Bearer key-two".to_owned()),
            (url.to_owned(), "Bearer key-one".to_owned()),
            (url.to_owned(), "Bearer key-one".to_owned()),
        ]
    );
    let observed = "2026-12-19T12:00:00Z".to_owned();
    let window = |id: &str, percent: f64, status, reset: &str, observed: &str, stale| {
        (
            id.to_owned(),
            Some(percent),
            status,
            reset.to_owned(),
            observed.to_owned(),
            stale,
        )
    };
    let expected = |observed: &str, stale| {
        vec![
            window(
                "five_hour",
                30.0,
                MeterStatus::Ok,
                "2026-11-21T15:00:00.000Z",
                observed,
                stale,
            ),
            window(
                "weekly",
                100.0,
                MeterStatus::Exhausted,
                "2026-11-23T00:00:00.000Z",
                observed,
                stale,
            ),
            window(
                "monthly",
                50.0,
                MeterStatus::Ok,
                "2026-12-01T00:00:00.000Z",
                observed,
                stale,
            ),
        ]
    };
    assert_eq!(
        (first.provider_id.as_str(), first.usage_status),
        ("opencode-go", UsageStatus::Ok)
    );
    assert_eq!(windows(&first), expected(&observed, false));
    assert_eq!(cached, first);
    assert_eq!(
        (redirected.usage_status, redirected.meters.len()),
        (UsageStatus::Error, 0)
    );
    assert_eq!(failed.usage_status, UsageStatus::Error);
    assert_eq!(windows(&failed), expected(&observed, true));
    assert_eq!(still, failed);
    assert_eq!(recovered.usage_status, UsageStatus::Ok);
    assert_eq!(windows(&recovered), expected("2026-12-19T12:02:00Z", false));
    assert_eq!(
        validator_diagnostics(&[first, redirected, failed, recovered]),
        Vec::<String>::new()
    );
}

#[test]
fn a_row_without_a_decoded_source_or_a_header_breaking_key_sends_nothing() {
    let mut cache = UsageCache::default();
    let mut fetches = 0;
    let mut fetch = |_: &str, _: &str| {
        fetches += 1;
        Ok((200, Vec::new()))
    };
    let kimi = cache.query(row("kimi"), "key", &[], clock(0, 0), &mut fetch);
    let mut undecoded = row("openrouter").clone();
    undecoded.usage.as_mut().unwrap().shape = "another_shape".to_owned();
    let undecoded = cache.query(&undecoded, "key", &[], clock(0, 0), &mut fetch);
    let injected = cache.query(
        row("opencode-go"),
        "key\r\nX-Other: 1",
        &[],
        clock(0, 0),
        &mut fetch,
    );
    let empty = cache.query(row("opencode-go"), "", &[], clock(0, 0), &mut fetch);
    assert_eq!(fetches, 0);
    assert_eq!(
        [
            kimi.usage_status,
            undecoded.usage_status,
            injected.usage_status,
            empty.usage_status
        ],
        [
            UsageStatus::Unsupported,
            UsageStatus::Unavailable,
            UsageStatus::Error,
            UsageStatus::Error
        ]
    );
    assert_eq!(
        validator_diagnostics(&[kimi, undecoded, injected, empty]),
        Vec::<String>::new()
    );
}

#[test]
fn a_key_for_another_inference_origin_is_not_sent_and_hides_the_prior_snapshot() {
    let file = |base: &str| {
        let root = json!({"overrides": [{"id": "opencode-go", "base_url": base, "forwards_credential": true}]});
        let mut catalog = Catalog::embedded().clone();
        let config = custom::parse(&root.to_string(), &catalog, &[]).unwrap();
        assert!(config.overrides[0].apply(&mut catalog, &[]));
        catalog.provider("opencode-go").unwrap().clone()
    };
    let env = |value: &str| [EnvironmentValue::new("OXAP_BASE_URL", value)];
    let plain = row("opencode-go");
    let gateway = file("https://gateway.invalid/v1");
    let same = file("https://opencode.ai/another/path");
    let named = Provider {
        base_url_env: vec!["PLAN_BASE_URL".to_owned()],
        ..plain.clone()
    };
    let mut cache = UsageCache::default();
    let mut fetches = 0;
    let mut read = |row: &Provider, environment: &[EnvironmentValue]| {
        let reading = cache.query(row, "key", environment, clock(0, 0), &mut |_, _| {
            fetches += 1;
            Ok((200, RECORDED.as_bytes().to_vec()))
        });
        (reading.usage_status, reading.meters.len())
    };
    let served = (UsageStatus::Ok, 3);
    let refused = (UsageStatus::Unavailable, 0);
    assert_eq!(read(plain, &[]), served);
    assert_eq!(read(&gateway, &[]), refused);
    assert_eq!(read(&same, &[]), served);
    assert_eq!(read(plain, &env("https://gateway.invalid")), refused);
    assert_eq!(read(plain, &env("http://opencode.ai")), refused);
    assert_eq!(read(plain, &env("not a url")), refused);
    assert_eq!(read(plain, &env("")), served);
    assert_eq!(read(&gateway, &env("https://opencode.ai")), served);
    let row_env = [EnvironmentValue::new(
        "PLAN_BASE_URL",
        "https://gateway.invalid",
    )];
    assert_eq!(read(&named, &row_env), refused);
    assert_eq!(fetches, 1);
}

#[test]
fn a_usage_fetch_reports_a_redirect_without_following_it_and_caps_the_body() {
    let elsewhere = TcpListener::bind("127.0.0.1:0").unwrap();
    let target = elsewhere.local_addr().unwrap();
    elsewhere.set_nonblocking(true).unwrap();
    let origin = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = origin.local_addr().unwrap();
    let server = thread::spawn(move || {
        let mut heads = Vec::new();
        for answer in [
            format!("HTTP/1.1 302 Found\r\nLocation: http://{target}/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            format!("HTTP/1.1 200 OK\r\nContent-Length: 65537\r\nConnection: close\r\n\r\n{}", "x".repeat(65_537)),
        ] {
            let (mut stream, _) = origin.accept().unwrap();
            let mut head = [0; 4096];
            let read = stream.read(&mut head).unwrap();
            heads.push(String::from_utf8_lossy(&head[..read]).to_lowercase());
            stream.write_all(answer.as_bytes()).unwrap();
        }
        heads
    });
    let url = format!("http://{address}/usage");
    let redirect = fetch_usage(&url, "Bearer key-one").unwrap();
    let oversized = fetch_usage(&url, "Bearer key-one");
    let heads = server.join().unwrap();
    assert_eq!((redirect.0, redirect.1.len()), (302, 0));
    assert_eq!(oversized, Err("usage response too large".to_owned()));
    assert!(heads
        .iter()
        .all(|head| head.starts_with("get /usage ")
            && head.contains("authorization: bearer key-one")));
    assert!(elsewhere.accept().is_err());
}
