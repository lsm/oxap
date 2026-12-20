use std::collections::HashMap;
use std::io::Read;
use std::time::{Duration, UNIX_EPOCH};

use oxap_provider_catalog::{EnvironmentValue, Provider, GLOBAL_BASE_URL_ENV};
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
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
    pub used_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
    pub status: MeterStatus,
    pub source: &'static str,
    pub observed_at: String,
    pub stale: bool,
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
        let whole = window.percent.fract() == 0.0 && (0.0..=100.0).contains(&window.percent);
        (whole && canonical_reset(&window.resets_at)).then(|| Meter {
            id: id.to_owned(),
            kind: "window",
            unit: "percent",
            used_percent: Some(window.percent.abs()),
            resets_at: Some(window.resets_at),
            status: if window.status == WindowStatus::Ok {
                MeterStatus::Ok
            } else {
                MeterStatus::Exhausted
            },
            source: "endpoint",
            observed_at: String::new(),
            stale: false,
        })
    })
    .collect()
}

type Decoder = fn(&[u8]) -> Option<Vec<Meter>>;

fn decoder(shape: &str) -> Option<Decoder> {
    match shape {
        "opencode_go" => Some(decode_opencode_go),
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
            if let Ok((200, body)) = fetch(&source.url, &format!("Bearer {key}")) {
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
