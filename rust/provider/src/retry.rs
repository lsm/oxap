const MAX_RETRIES: u32 = 3;
const BASE_DELAY_MS: u64 = 1000;
const DEFAULT_MAX_DELAY_MS: u64 = 60_000;
const DEFAULT_RATE_LIMIT_RETRIES: u32 = 8;
const JITTER_FACTOR: f64 = 0.2;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Clone, Debug)]
pub struct Attempts {
    max_delay_ms: u64,
    max_rate_limit_retries: u32,
    taken: u32,
    rate_limited: u32,
}

impl Attempts {
    pub fn new(max_delay_ms: Option<u64>, max_rate_limit_retries: Option<u32>) -> Self {
        Attempts {
            max_delay_ms: max_delay_ms.unwrap_or(DEFAULT_MAX_DELAY_MS),
            max_rate_limit_retries: max_rate_limit_retries.unwrap_or(DEFAULT_RATE_LIMIT_RETRIES),
            taken: 0,
            rate_limited: 0,
        }
    }

    pub fn after_transport_error(&mut self) -> Option<u64> {
        if self.taken >= MAX_RETRIES {
            return None;
        }
        let delay = self.backoff(self.taken);
        self.taken += 1;
        Some(delay)
    }

    pub fn after_status(
        &mut self,
        status: u16,
        server_delay_ms: Option<u64>,
        jitter: f64,
    ) -> Option<u64> {
        if !matches!(status, 429 | 500 | 502 | 503 | 504) {
            return None;
        }
        let rate_limit = status == 429;
        let (used, budget) = if rate_limit {
            (self.rate_limited, self.max_rate_limit_retries)
        } else {
            (self.taken, MAX_RETRIES)
        };
        if used >= budget {
            return None;
        }
        let mut delay = self.backoff(used);
        if rate_limit {
            let scale = 1.0 + JITTER_FACTOR * (jitter - 0.5) * 2.0;
            delay = ((delay as f64 * scale) as u64).min(self.max_delay_ms);
        }
        if let Some(server) = server_delay_ms.filter(|&ms| ms <= self.max_delay_ms) {
            delay = server;
        }
        if rate_limit {
            self.rate_limited += 1;
        } else {
            self.taken += 1;
        }
        Some(delay)
    }

    fn backoff(&self, used: u32) -> u64 {
        BASE_DELAY_MS
            .saturating_mul(1 << used.min(63))
            .min(self.max_delay_ms)
    }
}

pub fn retry_after_millis(value: &str, now_ms: u64) -> Option<u64> {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return seconds.checked_mul(1000);
    }
    let at = http_date_millis(value)?;
    (at > now_ms).then(|| at - now_ms)
}

fn http_date_millis(value: &str) -> Option<u64> {
    let [_, day, month, year, time, "GMT"] = value.split_whitespace().collect::<Vec<_>>()[..]
    else {
        return None;
    };
    let month = MONTHS.iter().position(|&name| name == month)? as u64 + 1;
    let day = u64::from(day.parse::<u8>().ok()?);
    let year = u64::from(year.parse::<u16>().ok()?);
    let clock: Vec<u64> = time
        .split(':')
        .map(|part| part.parse::<u8>().ok().map(u64::from))
        .collect::<Option<_>>()?;
    let [hour, minute, second] = clock[..] else {
        return None;
    };
    let shifted = if month <= 2 {
        year.checked_sub(1)?
    } else {
        year
    };
    let (era, year_of_era) = (shifted / 400, shifted % 400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day.checked_sub(1)?;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = (era * 146_097 + day_of_era).checked_sub(719_468)?;
    Some((days * 86_400 + hour * 3600 + minute * 60 + second) * 1000)
}
