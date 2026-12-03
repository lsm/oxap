use serde_json::{Map, Value};

use crate::{DiscoveredModel, ListingCache};

const CACHE_NAME: &str = "models-dev.json";
const MAX_BYTES: usize = 16 * 1024 * 1024;

pub(crate) fn load(cache: &ListingCache) -> Option<Value> {
    let value: Value = serde_json::from_slice(&cache.read(CACHE_NAME, MAX_BYTES)?).ok()?;
    value.is_object().then_some(value)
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
