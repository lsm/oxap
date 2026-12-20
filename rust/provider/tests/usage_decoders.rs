use oxap_provider::{Meter, MeterStatus, Reading, UsageCache, UsageClock, UsageStatus};
use oxap_provider_catalog::Catalog;
use oxap_validation::ProviderValidator;
use serde_json::{json, Value};

const MINIMAX: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../.claude/skills/verify/scripts/minimax-usage.json"
));
const OPENROUTER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../.claude/skills/verify/scripts/openrouter-usage.json"
));
const DEEPSEEK: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../.claude/skills/verify/scripts/deepseek-usage.json"
));
const ZAI: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../.claude/skills/verify/scripts/zai-usage.json"
));
const OBSERVED: &str = "2026-12-19T12:00:00Z";

fn read_at(cache: &mut UsageCache, id: &str, body: &str, at: i64) -> (Reading, Vec<[String; 2]>) {
    let row = Catalog::embedded().provider(id).unwrap();
    let mut sent = Vec::new();
    let now = UsageClock {
        monotonic_millis: at,
        unix_seconds: 1_797_681_600 + at as u64 / 1000,
    };
    let reading = cache.query(row, "recorded", &[], now, &mut |url, authorization| {
        sent.push([url.to_owned(), authorization.to_owned()]);
        Ok((200, body.as_bytes().to_vec()))
    });
    (reading, sent)
}

fn read(id: &str, body: &str) -> Reading {
    read_at(&mut UsageCache::default(), id, body, 0).0
}

fn meters(id: &str, body: &str) -> Value {
    let reading = read(id, body);
    assert_eq!(reading.usage_status, UsageStatus::Ok, "{body}");
    assert_eq!(diagnostics(&reading), Vec::<String>::new(), "{body}");
    json!(reading.meters)
}

fn refused(id: &str, body: &str) {
    let reading = read(id, body);
    assert_eq!(
        (reading.usage_status, reading.meters),
        (UsageStatus::Error, vec![]),
        "{body}"
    );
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

fn meter(members: Value) -> Value {
    let mut meter =
        json!({"status": "ok", "source": "endpoint", "observed_at": OBSERVED, "stale": false});
    let held = meter.as_object_mut().unwrap();
    held.extend(members.as_object().unwrap().clone());
    meter
}

fn window(id: &str, percent: f64, reset: &str) -> Value {
    meter(
        json!({"id": id, "kind": "window", "unit": "percent", "used_percent": percent, "resets_at": reset}),
    )
}

fn minimax(status: u8, used: &str, end: i64) -> String {
    json!({"model_remains": [{
        "model_name": "general",
        "current_interval_used_percent": used,
        "current_interval_status": status,
        "end_time": end,
        "current_weekly_used_percent": "19%",
        "current_weekly_status": 1,
        "weekly_end_time": 0
    }], "base_resp": {"status_code": 0}})
    .to_string()
}

fn openrouter(members: &str) -> Value {
    let body = format!("{{\"data\":{{{members}}}}}");
    let mut meter = meters("openrouter", &body)[0].take();
    let held = meter.as_object_mut().unwrap();
    held.retain(|name, _| ["used", "limit", "remaining", "status"].contains(&name.as_str()));
    meter
}

#[test]
fn each_recorded_response_is_requested_from_the_catalogued_url_and_decoded() {
    let tools = meter(
        json!({"id": "mcp_monthly", "kind": "window", "unit": "requests", "used": "1000", "limit": "1000", "used_percent": 100.0, "resets_at": "2026-10-03T04:00:00.000Z", "status": "exhausted"}),
    );
    let cases = [
        (
            "minimax-coding-plan",
            MINIMAX,
            "https://api.minimax.io/backend/account/token_plan/remains_percent",
            "Bearer recorded",
            json!([
                window("five_hour", 8.0, "2026-12-08T12:00:15.319Z"),
                window("weekly", 19.0, "2026-12-14T18:52:32.477Z")
            ]),
        ),
        (
            "openrouter",
            OPENROUTER,
            "https://openrouter.ai/api/v1/key",
            "Bearer recorded",
            json!([meter(
                json!({"id": "key", "kind": "spend", "unit": "usd", "used": "25.5", "limit": "100", "remaining": "74.5"})
            )]),
        ),
        (
            "deepseek",
            DEEPSEEK,
            "https://api.deepseek.com/user/balance",
            "Bearer recorded",
            json!([meter(
                json!({"id": "balance_cny", "kind": "balance", "unit": "cny", "remaining": "110.00"})
            )]),
        ),
        (
            "zai-coding-plan",
            ZAI,
            "https://api.z.ai/api/monitor/usage/quota/limit",
            "recorded",
            json!([
                tools,
                window("weekly", 25.0, "2026-09-21T14:13:20.000Z"),
                window("five_hour", 42.0, "2026-09-10T00:26:40.000Z")
            ]),
        ),
    ];
    for (id, body, url, authorization, expected) in cases {
        let (reading, sent) = read_at(&mut UsageCache::default(), id, body, 0);
        assert_eq!(sent, [[url.to_owned(), authorization.to_owned()]]);
        assert_eq!(reading.usage_status, UsageStatus::Ok, "{id}");
        assert_eq!(json!(reading.meters), expected, "{id}");
        assert_eq!(diagnostics(&reading), Vec::<String>::new(), "{id}");
    }
}

#[test]
fn an_in_band_minimax_refusal_keeps_the_previous_windows_stale() {
    let mut cache = UsageCache::default();
    let id = "minimax-coding-plan";
    let invalid =
        r#"{"model_remains":[],"base_resp":{"status_code":1016,"status_msg":"invalid api key"}}"#;
    let (first, _) = read_at(&mut cache, id, MINIMAX, 0);
    let (cached, sent) = read_at(&mut cache, id, invalid, 59_999);
    assert_eq!((&cached, sent.len()), (&first, 0));
    let (refused, sent) = read_at(&mut cache, id, invalid, 60_000);
    assert_eq!(sent.len(), 1);
    assert_eq!(refused.usage_status, UsageStatus::Error);
    let stale = first.meters.into_iter().map(|meter| Meter {
        stale: true,
        ..meter
    });
    assert_eq!(refused.meters, stale.collect::<Vec<_>>());
    assert_eq!(diagnostics(&refused), Vec::<String>::new());
}

#[test]
fn a_minimax_account_without_a_plan_reads_as_ok_with_no_windows() {
    let body = r#"{"base_resp":{"status_code":0,"status_msg":"success"}}"#;
    assert_eq!(meters("minimax-coding-plan", body), json!([]));
    refused(
        "minimax-coding-plan",
        r#"{"base_resp":{"status_code":1016,"status_msg":"invalid api key"}}"#,
    );
}

#[test]
fn a_minimax_window_reads_as_ok_exhausted_or_unlimited_by_its_status() {
    let id = "minimax-coding-plan";
    let five_hour = |status, used, end| meters(id, &minimax(status, used, end))[0].take();
    let epoch = "1970-01-01T00:00:00.000Z";
    assert_eq!(five_hour(1, "0.5%", 0), window("five_hour", 0.5, epoch));
    assert_eq!(five_hour(1, "-0%", 0), window("five_hour", 0.0, epoch));
    let mut spent = window("five_hour", 100.0, "9999-12-31T23:59:59.999Z");
    spent["status"] = json!("exhausted");
    assert_eq!(five_hour(2, "100%", 253_402_300_799_999), spent);
    assert_eq!(
        five_hour(3, "", -1),
        meter(
            json!({"id": "five_hour", "kind": "window", "unit": "percent", "status": "unlimited"})
        )
    );
    for (status, used, end) in [
        (0, "8%", 0),
        (4, "8%", 0),
        (1, "8", 0),
        (1, "%", 0),
        (1, "1.%", 0),
        (1, "1.2.3%", 0),
        (1, "1e1%", 0),
        (1, "101%", 0),
        (1, "-5%", 0),
        (1, "8%", -1),
        (1, "8%", 253_402_300_800_000),
    ] {
        refused(id, &minimax(status, used, end));
    }
    refused(id, &minimax(1, "8%", 0).replace("general", "video"));
    let failed = minimax(1, "8%", 0).replace("\"status_code\":0", "\"status_code\":1016");
    refused(id, &failed);
}

#[test]
fn an_openrouter_key_reports_the_spend_of_its_reset_period_against_its_cap() {
    let spend = r#""usage":4,"usage_daily":1,"usage_weekly":2,"usage_monthly":3"#;
    for (reset, used) in [
        ("null", Some("4")),
        ("\"daily\"", Some("1")),
        ("\"weekly\"", Some("2")),
        ("\"monthly\"", Some("3")),
        ("\"yearly\"", None),
    ] {
        let meter = openrouter(&format!("{spend},\"limit\":10,\"limit_reset\":{reset}"));
        assert_eq!(meter["used"].as_str(), used, "{reset}");
    }
    assert_eq!(
        openrouter(r#""usage":4,"include_byok_in_limit":true,"limit":10,"limit_remaining":6"#),
        json!({"limit": "10", "remaining": "6", "status": "ok"})
    );
    assert_eq!(
        openrouter(r#""usage":10,"limit":10,"limit_remaining":0.00"#),
        json!({"used": "10", "limit": "10", "remaining": "0.00", "status": "exhausted"})
    );
    assert_eq!(
        openrouter(r#""usage":2.5e-7,"limit":null,"limit_remaining":null"#),
        json!({"used": "0.00000025", "status": "unlimited"})
    );
    for members in [
        r#""limit":10"#,
        r#""usage":null,"limit":10"#,
        r#""usage":"4","limit":10"#,
        r#""usage":4,"limit":"10""#,
        r#""usage":4,"limit":10,"limit_remaining":true"#,
        r#""usage":4,"usage_daily":"1","limit_reset":"daily""#,
    ] {
        refused("openrouter", &format!("{{\"data\":{{{members}}}}}"));
    }
}

#[test]
fn an_amount_keeps_the_vendor_digits_and_expands_an_exponent() {
    for (sent, kept) in [
        ("10.00", "10.00"),
        ("0.1234567890123456789012", "0.1234567890123456789012"),
        ("-1.50", "-1.50"),
        ("5e0", "5"),
        ("1E+2", "100"),
        ("1.25e1", "12.5"),
        ("1.25e2", "125"),
        ("-1.5e-1", "-0.15"),
        ("12.5e-1", "1.25"),
        ("1e30", "1000000000000000000000000000000"),
    ] {
        let meter = openrouter(&format!("\"usage\":{sent}"));
        assert_eq!(meter["used"], kept, "{sent}");
    }
    for sent in ["1e31", "1e-31", "1e999"] {
        refused("openrouter", &format!("{{\"data\":{{\"usage\":{sent}}}}}"));
    }
}

#[test]
fn a_deepseek_account_reports_one_balance_per_currency() {
    let body = |available: bool, infos: Value| {
        json!({"is_available": available, "balance_infos": infos}).to_string()
    };
    let both = json!([
        {"currency": "USD", "total_balance": "0.00"},
        {"currency": "CNY", "total_balance": "5"}
    ]);
    let balances = |available| {
        let held = meters("deepseek", &body(available, both.clone()));
        let held = held.as_array().unwrap().iter();
        held.map(|m| [&m["id"], &m["unit"], &m["remaining"], &m["status"]].map(Value::to_string))
            .collect::<Vec<_>>()
    };
    let row = |text: [&str; 4]| text.map(|text| format!("\"{text}\""));
    let usd = row(["balance_usd", "usd", "0.00", "exhausted"]);
    let cny = |status| row(["balance_cny", "cny", "5", status]);
    assert_eq!(balances(true), [usd.clone(), cny("ok")]);
    assert_eq!(balances(false), [usd, cny("exhausted")]);
    assert_eq!(meters("deepseek", &body(true, json!([]))), json!([]));
    for infos in [
        json!([{"currency": "USD", "total_balance": "1"}, {"currency": "USD", "total_balance": "2"}]),
        json!([{"currency": "EUR", "total_balance": "1"}]),
        json!([{"currency": "USD", "total_balance": "1e3"}]),
        json!([{"currency": "USD", "total_balance": ""}]),
        json!([{"currency": "USD", "total_balance": 1}]),
    ] {
        refused("deepseek", &body(true, infos));
    }
}

#[test]
fn a_zai_limit_is_named_by_its_type_and_duration() {
    let id = "zai-coding-plan";
    let body = |limits: Value| json!({"data": {"limits": limits}}).to_string();
    let bare =
        meter(json!({"id": "five_hour", "kind": "window", "unit": "percent", "used_percent": 7.0}));
    let token = json!({"type": "TOKENS_LIMIT", "percentage": 7, "usage": "ignored"});
    let unknown = json!({"type": "OTHER_LIMIT", "percentage": 900});
    assert_eq!(meters(id, &body(json!([unknown, token]))), json!([bare]));
    assert_eq!(
        read(
            id,
            &body(json!([{"type": "CREDIT_LIMIT", "percentage": 100}]))
        )
        .meters[0]
            .status,
        MeterStatus::Exhausted
    );
    for limits in [
        json!([]),
        json!([unknown]),
        json!([token, {"type": "CREDIT_LIMIT", "percentage": 9}]),
        json!([{"type": "TOKENS_LIMIT", "unit": 6, "percentage": 7}]),
        json!([{"type": "TOKENS_LIMIT", "unit": null, "percentage": 7}]),
        json!([{"type": "TOKENS_LIMIT", "percentage": 100.5}]),
        json!([{"type": "TOKENS_LIMIT", "percentage": -1}]),
        json!([{"type": "TOKENS_LIMIT", "percentage": 7, "nextResetTime": -1}]),
        json!([{"type": "TIME_LIMIT", "percentage": 7, "usage": "1000"}]),
    ] {
        refused(id, &body(limits));
    }
    refused(id, r#"{"code":401,"success":false}"#);
}
