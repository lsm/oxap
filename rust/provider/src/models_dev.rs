use std::io::Read;
use std::path::Path;
use std::time::Duration;

use oxap_provider_catalog::Catalog;
use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, ACCEPT_ENCODING};
use serde_json::{Map, Value};

use crate::{home_listing_cache, DiscoveredModel, ListingCache, LISTING_MAX_AGE};

const CACHE_NAME: &str = "models-dev.json";
const MAX_BYTES: usize = 16 * 1024 * 1024;
const URL: &str = "https://models.dev/api.json";
const FETCH_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn load(cache: &ListingCache) -> Option<Value> {
    let value: Value = serde_json::from_slice(&cache.read(CACHE_NAME, MAX_BYTES)?).ok()?;
    value.is_object().then_some(value)
}

pub fn refresh_models_dev_cache(home: &Path, catalog: &Catalog) -> bool {
    let cache = home_listing_cache(home);
    if cache.fresh(CACHE_NAME, LISTING_MAX_AGE) && load(&cache).is_some() {
        return false;
    }
    let Some(body) = download() else { return false };
    let Ok(mut providers) = serde_json::from_slice::<Map<String, Value>>(&body) else {
        return false;
    };
    let keys: Vec<_> = catalog
        .providers
        .iter()
        .map(|row| row.models_dev.as_str())
        .filter(|key| !key.is_empty())
        .collect();
    providers.retain(|key, value| keys.contains(&key.as_str()) && value["models"].is_object());
    if providers.is_empty() {
        return false;
    }
    providers.insert("$sought".into(), serde_json::json!(keys));
    serde_json::to_vec(&providers).is_ok_and(|bytes| cache.write(CACHE_NAME, &bytes))
}

fn download() -> Option<Vec<u8>> {
    let mut body = Vec::new();
    Client::builder()
        .timeout(FETCH_TIMEOUT)
        .build()
        .ok()?
        .get(URL)
        .header(ACCEPT, "application/json")
        .header(ACCEPT_ENCODING, "identity")
        .send()
        .ok()?
        .error_for_status()
        .ok()?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut body)
        .ok()?;
    (body.len() <= MAX_BYTES).then_some(body)
}

pub(crate) fn lacks_figures(model: &DiscoveredModel) -> bool {
    model.context_window == 0
        || model.max_tokens == 0
        || model.reasoning.is_none()
        || model.image_input.is_none()
}

pub(crate) fn facts(
    models: &Value,
    id: &str,
    anthropic: bool,
    figures: bool,
) -> Map<String, Value> {
    let entry = models.get(id).or_else(|| {
        let (base, suffix) = id.rsplit_once('-')?;
        (anthropic && suffix.len() == 8 && suffix.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| models.get(base))
            .flatten()
    });
    let mut facts = Map::new();
    let Some(entry) = entry else { return facts };
    if entry["status"] == "deprecated" {
        facts.insert("lifecycle".into(), "deprecated".into());
    }
    if figures {
        for name in ["family", "release_date"] {
            if let Some(value) = entry[name].as_str().filter(|value| !value.is_empty()) {
                facts.insert(name.into(), value.into());
            }
        }
        let cost: Map<_, _> = ["input", "output", "cache_read", "cache_write"]
            .into_iter()
            .filter_map(|name| {
                let value = &entry["cost"][name];
                (value.as_f64()? >= 0.0).then(|| (name.into(), value.clone()))
            })
            .collect();
        if !cost.is_empty() {
            facts.insert("cost".into(), cost.into());
        }
    }
    facts
}
