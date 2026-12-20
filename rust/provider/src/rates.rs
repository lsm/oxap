use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use crate::usage::{exhausted_if, reset_stamp, usage_digest, Meter, Reading, UsageStatus};

pub const RATE_FALLBACK_MILLIS: i64 = 60_000;

const RATES: [(&str, &str); 4] = [
    ("requests", "requests"),
    ("tokens", "tokens"),
    ("input_tokens", "tokens"),
    ("output_tokens", "tokens"),
];

#[derive(Default)]
struct Seen {
    limit: Option<u64>,
    remaining: Option<u64>,
    reset: Option<(i64, String)>,
}

struct Rate {
    meter: Meter,
    observed: i64,
    expires: i64,
}

#[derive(Default)]
pub struct RateLimits {
    entries: Mutex<HashMap<([u8; 32], usize), Rate>>,
    renewals: Mutex<HashMap<[u8; 32], [u8; 32]>>,
}

impl RateLimits {
    pub fn observe<'a>(
        &self,
        provider_id: &str,
        key: &str,
        headers: impl IntoIterator<Item = (&'a str, &'a str)>,
        now: i64,
    ) {
        let Some(observed_at) = reset_stamp(now) else {
            return;
        };
        let digest = usage_digest(provider_id, key);
        let seen = read_headers(headers, now);
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        for (index, (seen, (id, unit))) in seen.into_iter().zip(RATES).enumerate() {
            let slot = (digest, index);
            if (seen.limit.is_none() && seen.remaining.is_none())
                || entries.get(&slot).is_some_and(|held| held.observed > now)
            {
                continue;
            }
            let (expires, resets_at) = match seen.reset {
                Some((millis, stamp)) => (millis, Some(stamp)),
                None => (now + RATE_FALLBACK_MILLIS, None),
            };
            let meter = Meter {
                limit: seen.limit.map(|amount| amount.to_string()),
                remaining: seen.remaining.map(|amount| amount.to_string()),
                resets_at,
                source: "headers",
                observed_at: observed_at.clone(),
                ..Meter::endpoint(id, "rate", unit, exhausted_if(seen.remaining == Some(0)))
            };
            entries.insert(
                slot,
                Rate {
                    meter,
                    observed: now,
                    expires,
                },
            );
        }
        entries.retain(|_, rate| now < rate.expires);
    }

    pub fn renew(&self, provider_id: &str, held: &str, current: &str) {
        let held = usage_digest(provider_id, held);
        let current = usage_digest(provider_id, current);
        let mut renewals = self.renewals.lock().unwrap_or_else(PoisonError::into_inner);
        renewals.remove(&current);
        if held != current {
            renewals.insert(held, current);
        }
    }

    pub fn merge(&self, mut reading: Reading, key: &str, now: i64) -> Reading {
        let held = usage_digest(&reading.provider_id, key);
        let digest = self
            .renewals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&held)
            .copied()
            .unwrap_or(held);
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        entries.retain(|_, rate| now < rate.expires);
        let stale = reading.usage_status == UsageStatus::Error;
        for index in 0..RATES.len() {
            if let Some(rate) = entries.get(&(digest, index)) {
                reading.meters.push(Meter {
                    stale,
                    ..rate.meter.clone()
                });
                if !stale {
                    reading.usage_status = UsageStatus::Ok;
                }
            }
        }
        reading
    }
}

fn read_headers<'a>(
    headers: impl IntoIterator<Item = (&'a str, &'a str)>,
    now: i64,
) -> [Seen; RATES.len()] {
    let mut seen: [Seen; RATES.len()] = Default::default();
    for (name, value) in headers {
        let name = name.to_ascii_lowercase();
        let (id, field, absolute) = if let Some(rest) = name.strip_prefix("anthropic-ratelimit-") {
            let Some((id, field)) = rest.rsplit_once('-') else {
                continue;
            };
            (id, field, true)
        } else if let Some(rest) = name.strip_prefix("x-ratelimit-") {
            let Some((field, id)) = rest.split_once('-') else {
                continue;
            };
            (id, field, false)
        } else {
            continue;
        };
        let index = match (id, absolute) {
            ("requests", _) => 0,
            ("tokens", false) => 1,
            ("input-tokens", true) => 2,
            ("output-tokens", true) => 3,
            _ => continue,
        };
        let seen = &mut seen[index];
        match field {
            "limit" => seen.limit = amount(value),
            "remaining" => seen.remaining = amount(value),
            "reset" => {
                let reset = if absolute {
                    absolute_reset(value)
                } else {
                    relative_reset(value, now)
                };
                if let Some(reset) = reset.and_then(|at| Some((at, reset_stamp(at)?))) {
                    seen.reset = Some(reset);
                }
            }
            _ => {}
        }
    }
    seen
}

fn all_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn amount(value: &str) -> Option<u64> {
    value.parse().ok().filter(|_| all_digits(value))
}

fn utc_millis(stamp: &str) -> Option<i64> {
    let at = humantime::parse_rfc3339(&format!("{stamp}Z")).ok()?;
    let elapsed = at.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(elapsed.as_millis()).ok()
}

fn absolute_reset(value: &str) -> Option<i64> {
    let (stamp, offset) = match value.strip_suffix('Z') {
        Some(stamp) => (stamp, 0),
        None => {
            let split = value.len().checked_sub(6)?;
            let (stamp, zone) = (value.get(..split)?, value.get(split..)?);
            let ahead = |clock: &str| utc_millis(&format!("1970-01-01T{clock}:00"));
            let offset = match zone.strip_prefix('-') {
                Some(clock) => -ahead(clock)?,
                None => ahead(zone.strip_prefix('+')?)?,
            };
            (stamp, offset)
        }
    };
    let fraction = stamp.get(19..)?;
    let whole = fraction.is_empty() || fraction.strip_prefix('.').is_some_and(all_digits);
    if !whole || stamp.get(17..19)? == "60" {
        return None;
    }
    Some(utc_millis(stamp)? - offset)
}

fn relative_reset(value: &str, now: i64) -> Option<i64> {
    const UNITS: [(&str, f64); 5] = [
        ("ms", 1.0),
        ("s", 1_000.0),
        ("m", 60_000.0),
        ("h", 3_600_000.0),
        ("d", 86_400_000.0),
    ];
    let mut rest = value;
    let mut millis = 0.0;
    while !rest.is_empty() {
        let (number, tail) = rest.split_at(rest.find(|c: char| !c.is_ascii_digit() && c != '.')?);
        let (unit, scale) = UNITS.iter().find(|(unit, _)| tail.starts_with(unit))?;
        millis += number.parse::<f64>().ok()? * scale;
        rest = &tail[unit.len()..];
    }
    (!value.is_empty() && millis < 253_402_300_800_000.0).then(|| now + millis.round() as i64)
}
