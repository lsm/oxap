use std::fmt;

use serde_json::{Map, Value};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscoveredModel {
    pub id: String,
    pub name: String,
    pub context_window: u32,
    pub max_tokens: u32,
    pub reasoning: Option<bool>,
    pub image_input: Option<bool>,
    pub chat_endpoint: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidListing;

impl fmt::Display for InvalidListing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid model listing")
    }
}

impl std::error::Error for InvalidListing {}

pub fn parse_model_listing(data: &[u8]) -> Result<Vec<DiscoveredModel>, InvalidListing> {
    let top: Value = serde_json::from_slice(data).map_err(|_| InvalidListing)?;
    let Some(Value::Array(entries)) = top.as_object().and_then(|top| top.get("data")) else {
        return Err(InvalidListing);
    };
    Ok(entries
        .iter()
        .filter_map(Value::as_object)
        .filter_map(discovered_model)
        .collect())
}

fn discovered_model(item: &Map<String, Value>) -> Option<DiscoveredModel> {
    let id = item
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())?;
    let chat_endpoint = match item.get("supported_endpoints") {
        Some(Value::Array(endpoints)) => {
            endpoints
                .iter()
                .all(|endpoint| endpoint.is_string() || endpoint.is_null())
                && endpoints
                    .iter()
                    .any(|endpoint| endpoint == "/chat/completions")
        }
        _ => false,
    };
    let reasoning = first_bool(item, &["supports_reasoning", "reasoning"])
        .or_else(|| reports_effort_levels(item));
    let image_input = first_bool(item, &["supports_image_in", "vision"]).or_else(|| {
        let lists =
            ["modalities", "input_modalities"].map(|name| item.get(name).and_then(Value::as_array));
        if lists.iter().flatten().any(|list| names_image(list)) {
            Some(true)
        } else if lists.iter().any(Option::is_some) {
            Some(false)
        } else {
            None
        }
    });
    Some(DiscoveredModel {
        id: id.to_owned(),
        name: item
            .get("display_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        context_window: first_positive(item, &["context_length", "context_window"]),
        max_tokens: first_positive(item, &["max_output_tokens", "max_tokens"]),
        reasoning,
        image_input,
        chat_endpoint,
    })
}

fn first_positive(item: &Map<String, Value>, names: &[&str]) -> u32 {
    names
        .iter()
        .filter_map(|name| item.get(*name).and_then(Value::as_f64))
        .find(|value| (0.0..=f64::from(u32::MAX)).contains(value))
        .map_or(0, |value| value as u32)
}

fn first_bool(item: &Map<String, Value>, names: &[&str]) -> Option<bool> {
    names
        .iter()
        .find_map(|name| item.get(*name).and_then(Value::as_bool))
}

fn reports_effort_levels(item: &Map<String, Value>) -> Option<bool> {
    let levels = item.get("effort")?.get("supported_levels")?.as_array()?;
    (!levels.is_empty()).then_some(true)
}

fn names_image(values: &[Value]) -> bool {
    values
        .iter()
        .filter_map(Value::as_str)
        .any(|text| text.eq_ignore_ascii_case("image"))
}
