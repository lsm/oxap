use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

#[derive(Debug, PartialEq, Eq)]
pub enum Granted {
    Live(String),
    Expired,
    Unknown,
}

struct Held {
    provider: String,
    key: Option<String>,
    expires_at_ms: i64,
}

#[derive(Default)]
pub struct Grants {
    held: Mutex<(u64, HashMap<String, Held>)>,
}

impl Grants {
    pub fn bind(&self, provider: &str, key: String, expires_at_ms: i64) -> String {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.0 += 1;
        let reference = format!("grant:{provider}:{}", held.0);
        let grant = Held {
            provider: provider.into(),
            key: Some(key),
            expires_at_ms,
        };
        held.1.insert(reference.clone(), grant);
        reference
    }

    pub fn lookup(&self, reference: &str, provider: &str, now_ms: i64) -> Granted {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        for grant in held.1.values_mut() {
            if now_ms >= grant.expires_at_ms {
                grant.key = None;
            }
        }
        let Some(grant) = held
            .1
            .get(reference)
            .filter(|grant| grant.provider == provider)
        else {
            return Granted::Unknown;
        };
        grant.key.clone().map_or(Granted::Expired, Granted::Live)
    }

    pub fn release(&self) {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .1
            .clear();
    }
}
