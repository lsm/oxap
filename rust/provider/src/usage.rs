use std::collections::HashMap;
use std::io::Read;
use std::time::{Duration, UNIX_EPOCH};

use oxap_provider_catalog::{EnvironmentValue, Provider, GLOBAL_BASE_URL_ENV};
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

pub const USAGE_REFRESH_MILLIS: i64 = 60_000;
pub const USAGE_FETCH_TIMEOUT: Duration = Duration::from_secs(5);
pub const MAX_USAGE_BYTES: u64 = 65_536;

pub type UsageAnswer = Result<(u16, Vec<u8>), String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageStatus {
    Ok,
    Unsupported,
    Unavailable,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MeterStatus {
    Ok,
    Exhausted,
    Unlimited,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Meter {
    pub id: String,
    pub kind: &'static str,
    pub unit: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
    pub status: MeterStatus,
    pub source: &'static str,
    pub observed_at: String,
    pub stale: bool,
}

impl Meter {
    pub(crate) fn endpoint(
        id: &str,
        kind: &'static str,
        unit: &'static str,
        status: MeterStatus,
    ) -> Self {
        Self {
            id: id.to_owned(),
            kind,
            unit,
            used: None,
            limit: None,
            remaining: None,
            used_percent: None,
            resets_at: None,
            status,
            source: "endpoint",
            observed_at: String::new(),
            stale: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Reading {
    pub provider_id: String,
    pub usage_status: UsageStatus,
    pub meters: Vec<Meter>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsageClock {
    pub monotonic_millis: i64,
    pub unix_seconds: u64,
}

pub fn decode_opencode_go(body: &[u8]) -> Option<Vec<Meter>> {
    #[derive(Deserialize)]
    struct Body {
        usage: Windows,
    }
    #[derive(Deserialize)]
    struct Windows {
        rolling: Window,
        weekly: Window,
        monthly: Window,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Window {
        status: WindowStatus,
        percent: f64,
        resets_at: String,
    }
    #[derive(Deserialize, PartialEq)]
    enum WindowStatus {
        #[serde(rename = "ok")]
        Ok,
        #[serde(rename = "rate-limited")]
        RateLimited,
    }
    let usage = serde_json::from_slice::<Body>(body).ok()?.usage;
    [
        ("five_hour", usage.rolling),
        ("weekly", usage.weekly),
        ("monthly", usage.monthly),
    ]
    .into_iter()
    .map(|(id, window)| {
        let used_percent = percent(window.percent).filter(|used| used.fract() == 0.0)?;
        let status = exhausted_if(window.status == WindowStatus::RateLimited);
        canonical_reset(&window.resets_at).then(|| Meter {
            used_percent: Some(used_percent),
            resets_at: Some(window.resets_at),
            ..Meter::endpoint(id, "window", "percent", status)
        })
    })
    .collect()
}

pub(crate) fn exhausted_if(spent: bool) -> MeterStatus {
    if spent {
        MeterStatus::Exhausted
    } else {
        MeterStatus::Ok
    }
}

fn percent(value: f64) -> Option<f64> {
    (0.0..=100.0).contains(&value).then(|| value.abs())
}

pub(crate) fn reset_stamp(millis: i64) -> Option<String> {
    (0..253_402_300_800_000).contains(&millis).then(|| {
        let at = UNIX_EPOCH + Duration::from_millis(millis.unsigned_abs());
        humantime::format_rfc3339_millis(at).to_string()
    })
}

fn is_decimal(text: &str) -> bool {
    text.strip_prefix('-')
        .unwrap_or(text)
        .splitn(2, '.')
        .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn is_zero(text: &str) -> bool {
    text.trim_matches(['-', '0', '.']).is_empty()
}

fn amount(value: &RawValue) -> Option<String> {
    let text = value.get();
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    if !is_decimal(mantissa) {
        return None;
    }
    let exponent = exponent
        .parse::<i8>()
        .ok()
        .filter(|exponent| exponent.unsigned_abs() <= 30)?;
    if exponent == 0 {
        return Some(mantissa.to_owned());
    }
    let unsigned = mantissa.trim_start_matches('-');
    let sign = &mantissa[..mantissa.len() - unsigned.len()];
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let digits = format!("{whole}{fraction}");
    let point = whole.len() as i64 + i64::from(exponent);
    Some(match usize::try_from(point) {
        Ok(point) if point >= digits.len() => format!("{sign}{digits:0<point$}"),
        Ok(point) if point > 0 => format!("{sign}{}.{}", &digits[..point], &digits[point..]),
        _ => format!(
            "{sign}0.{}{digits}",
            "0".repeat(point.unsigned_abs() as usize)
        ),
    })
}

fn optional<T, U>(value: Option<T>, read: fn(T) -> Option<U>) -> Option<Option<U>> {
    match value {
        Some(value) => read(value).map(Some),
        None => Some(None),
    }
}

#[derive(Deserialize)]
struct Data<T> {
    data: T,
}

fn decode_minimax(body: &[u8]) -> Option<Vec<Meter>> {
    #[derive(Deserialize)]
    struct Body {
        model_remains: Option<Vec<Pool>>,
        base_resp: Outcome,
    }
    #[derive(Deserialize)]
    struct Outcome {
        status_code: i64,
    }
    #[derive(Deserialize)]
    struct Pool {
        model_name: String,
        current_interval_used_percent: String,
        current_interval_status: u8,
        end_time: i64,
        current_weekly_used_percent: String,
        current_weekly_status: u8,
        weekly_end_time: i64,
    }
    let window = |id, status, used: String, end| {
        let meter = |status| Meter::endpoint(id, "window", "percent", status);
        if status == 3 {
            return Some(meter(MeterStatus::Unlimited));
        }
        let used = used.strip_suffix('%').filter(|used| is_decimal(used))?;
        matches!(status, 1 | 2).then_some(Meter {
            used_percent: Some(percent(used.parse().ok()?)?),
            resets_at: Some(reset_stamp(end)?),
            ..meter(exhausted_if(status == 2))
        })
    };
    let body = serde_json::from_slice::<Body>(body).ok()?;
    if body.base_resp.status_code != 0 {
        return None;
    }
    let Some(pools) = body.model_remains else {
        return Some(Vec::new());
    };
    let pool = pools
        .into_iter()
        .find(|pool| pool.model_name == "general")?;
    let (status, used) = (
        pool.current_interval_status,
        pool.current_interval_used_percent,
    );
    let five_hour = window("five_hour", status, used, pool.end_time)?;
    let (status, used) = (pool.current_weekly_status, pool.current_weekly_used_percent);
    let weekly = window("weekly", status, used, pool.weekly_end_time)?;
    Some(vec![five_hour, weekly])
}

fn decode_openrouter(body: &[u8]) -> Option<Vec<Meter>> {
    #[derive(Deserialize)]
    struct Key {
        limit: Option<Box<RawValue>>,
        limit_remaining: Option<Box<RawValue>>,
        limit_reset: Option<String>,
        #[serde(default)]
        include_byok_in_limit: bool,
        usage: Box<RawValue>,
        usage_daily: Option<Box<RawValue>>,
        usage_weekly: Option<Box<RawValue>>,
        usage_monthly: Option<Box<RawValue>>,
    }
    let key = serde_json::from_slice::<Data<Key>>(body).ok()?.data;
    let spent = match key.limit_reset.as_deref() {
        None | Some("") => Some(key.usage),
        Some("daily") => key.usage_daily,
        Some("weekly") => key.usage_weekly,
        Some("monthly") => key.usage_monthly,
        Some(_) => None,
    };
    let spent = spent.filter(|_| !key.include_byok_in_limit);
    let limit = optional(key.limit.as_deref(), amount)?;
    let remaining = optional(key.limit_remaining.as_deref(), amount)?;
    let status = match limit {
        None => MeterStatus::Unlimited,
        Some(_) => exhausted_if(remaining.as_deref().is_some_and(is_zero)),
    };
    Some(vec![Meter {
        used: optional(spent.as_deref(), amount)?,
        limit,
        remaining,
        ..Meter::endpoint("key", "spend", "usd", status)
    }])
}

fn decode_deepseek(body: &[u8]) -> Option<Vec<Meter>> {
    #[derive(Deserialize)]
    struct Body {
        is_available: bool,
        balance_infos: Vec<Balance>,
    }
    #[derive(Deserialize)]
    struct Balance {
        currency: String,
        total_balance: String,
    }
    let body = serde_json::from_slice::<Body>(body).ok()?;
    let mut meters: Vec<Meter> = Vec::new();
    for info in body.balance_infos {
        let (id, unit) = match info.currency.as_str() {
            "CNY" => ("balance_cny", "cny"),
            "USD" => ("balance_usd", "usd"),
            _ => return None,
        };
        if meters.iter().any(|held| held.id == id) || !is_decimal(&info.total_balance) {
            return None;
        }
        let status = exhausted_if(!body.is_available || is_zero(&info.total_balance));
        meters.push(Meter {
            remaining: Some(info.total_balance),
            ..Meter::endpoint(id, "balance", unit, status)
        });
    }
    Some(meters)
}

fn decode_zai(body: &[u8]) -> Option<Vec<Meter>> {
    #[derive(Deserialize)]
    struct Limits {
        limits: Vec<Limit>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Limit {
        r#type: String,
        #[serde(default = "hours")]
        unit: u8,
        #[serde(default = "five")]
        number: u8,
        percentage: f64,
        current_value: Option<Box<RawValue>>,
        usage: Option<Box<RawValue>>,
        next_reset_time: Option<i64>,
    }
    fn hours() -> u8 {
        3
    }
    fn five() -> u8 {
        5
    }
    let limits = serde_json::from_slice::<Data<Limits>>(body)
        .ok()?
        .data
        .limits;
    let mut meters: Vec<Meter> = Vec::new();
    for limit in limits {
        let (id, unit, used, cap) = match (limit.r#type.as_str(), limit.unit, limit.number) {
            ("TIME_LIMIT", ..) => ("mcp_monthly", "requests", limit.current_value, limit.usage),
            ("TOKENS_LIMIT" | "CREDIT_LIMIT", 3, 5) => ("five_hour", "percent", None, None),
            ("TOKENS_LIMIT" | "CREDIT_LIMIT", 6, 1) => ("weekly", "percent", None, None),
            ("TOKENS_LIMIT" | "CREDIT_LIMIT", ..) => return None,
            _ => continue,
        };
        if meters.iter().any(|held| held.id == id) {
            return None;
        }
        let used_percent = percent(limit.percentage)?;
        meters.push(Meter {
            used: optional(used.as_deref(), amount)?,
            limit: optional(cap.as_deref(), amount)?,
            used_percent: Some(used_percent),
            resets_at: optional(limit.next_reset_time, reset_stamp)?,
            ..Meter::endpoint(id, "window", unit, exhausted_if(used_percent >= 100.0))
        });
    }
    (!meters.is_empty()).then_some(meters)
}

type Decoder = fn(&[u8]) -> Option<Vec<Meter>>;

fn decoder(shape: &str) -> Option<Decoder> {
    match shape {
        "opencode_go" => Some(decode_opencode_go),
        "minimax_remains" => Some(decode_minimax),
        "openrouter_key" => Some(decode_openrouter),
        "deepseek_balance" => Some(decode_deepseek),
        "zai_quota_limit" => Some(decode_zai),
        _ => None,
    }
}

fn canonical_reset(text: &str) -> bool {
    matches!(text.len(), 20 | 24)
        && humantime::parse_rfc3339(text)
            .is_ok_and(|at| humantime::format_rfc3339_seconds(at).to_string()[..19] == text[..19])
}

fn origin_allowed(row: &Provider, usage_url: &str, environment: &[EnvironmentValue]) -> bool {
    let origin = |url: &str| reqwest::Url::parse(url).ok().map(|url| url.origin());
    let wanted = origin(usage_url);
    let mut names =
        std::iter::once(GLOBAL_BASE_URL_ENV).chain(row.base_url_env.iter().map(String::as_str));
    let given = names.find_map(|name| {
        environment
            .iter()
            .find(|held| held.name == name && !held.value.is_empty())
    });
    match given {
        Some(held) => origin(&held.value) == wanted,
        None => row
            .endpoints
            .iter()
            .filter(|endpoint| endpoint.catalogued_carries_version.is_some())
            .all(|endpoint| origin(&endpoint.base_url) == wanted),
    }
}

pub fn usage_digest(provider_id: &str, key: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(provider_id.as_bytes());
    hash.update([0]);
    hash.update(key.as_bytes());
    hash.finalize().into()
}

pub fn fetch_usage(url: &str, authorization: &str) -> UsageAnswer {
    let client = reqwest::blocking::Client::builder()
        .redirect(Policy::none())
        .timeout(USAGE_FETCH_TIMEOUT)
        .build()
        .map_err(|error| error.to_string())?;
    let response = client
        .get(url)
        .header("Authorization", authorization)
        .send()
        .map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    let mut body = Vec::new();
    response
        .take(MAX_USAGE_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|error| error.to_string())?;
    if body.len() as u64 > MAX_USAGE_BYTES {
        return Err("usage response too large".to_owned());
    }
    Ok((status, body))
}

#[derive(Default)]
struct Snapshot {
    next: i64,
    meters: Vec<Meter>,
    failed: bool,
}

#[derive(Default)]
pub struct UsageCache {
    entries: HashMap<[u8; 32], Snapshot>,
}

impl UsageCache {
    pub fn query(
        &mut self,
        row: &Provider,
        key: &str,
        environment: &[EnvironmentValue],
        now: UsageClock,
        fetch: &mut dyn FnMut(&str, &str) -> UsageAnswer,
    ) -> Reading {
        let reading = |usage_status, meters| Reading {
            provider_id: row.id.clone(),
            usage_status,
            meters,
        };
        let Some(source) = row.usage.as_ref() else {
            return reading(UsageStatus::Unsupported, Vec::new());
        };
        let decode =
            decoder(&source.shape).filter(|_| origin_allowed(row, &source.url, environment));
        let Some(decode) = decode else {
            return reading(UsageStatus::Unavailable, Vec::new());
        };
        let snapshot = self.entries.entry(usage_digest(&row.id, key)).or_default();
        if now.monotonic_millis >= snapshot.next {
            if key.is_empty() || key.contains(['\r', '\n']) {
                return reading(UsageStatus::Error, Vec::new());
            }
            snapshot.next = now.monotonic_millis + USAGE_REFRESH_MILLIS;
            snapshot.failed = true;
            let authorization = match source.shape.as_str() {
                "zai_quota_limit" => key.to_owned(),
                _ => format!("Bearer {key}"),
            };
            if let Ok((200, body)) = fetch(&source.url, &authorization) {
                if let Some(mut meters) = decode(&body) {
                    let observed = UNIX_EPOCH + Duration::from_secs(now.unix_seconds);
                    let observed = humantime::format_rfc3339_seconds(observed).to_string();
                    meters
                        .iter_mut()
                        .for_each(|meter| meter.observed_at = observed.clone());
                    snapshot.meters = meters;
                    snapshot.failed = false;
                }
            }
        }
        let mut meters = snapshot.meters.clone();
        meters
            .iter_mut()
            .for_each(|meter| meter.stale = snapshot.failed);
        let status = if snapshot.failed {
            UsageStatus::Error
        } else {
            UsageStatus::Ok
        };
        reading(status, meters)
    }
}
