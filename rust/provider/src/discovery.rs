use std::collections::BTreeMap;
use std::io::Read;
use std::time::Duration;

use oxap_provider_catalog::{Catalog, EnvironmentValue, StoredCredential, LOADER_WIRES};
use reqwest::blocking::Client;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, ACCEPT_ENCODING};

use crate::{bearer_value, parse_model_listing, DiscoveredModel, Model, MAX_LISTING_BYTES};

pub const LISTING_FETCH_TIMEOUT: Duration = Duration::from_secs(20);
const LISTING_CONTEXT_WINDOW: u32 = 128_000;
const LISTING_MAX_TOKENS: u32 = 8_192;

#[derive(Clone, Debug, PartialEq)]
pub struct ListedModel {
    pub model: Model,
    pub name: String,
    pub context_window: u32,
    pub image_input: bool,
    pub discovered: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Discovery {
    pub models: Vec<ListedModel>,
    pub key_refused: Vec<String>,
}

pub struct Discoverer<'a> {
    pub catalog: &'a Catalog,
    pub environment: &'a [EnvironmentValue],
    pub stored: &'a dyn Fn(&str) -> Option<StoredCredential>,
}

struct ListingTarget {
    id: String,
    wire: String,
    base_url: String,
    models_url: String,
    headers: BTreeMap<String, String>,
}

#[derive(Clone, Copy)]
struct Refusal {
    key: bool,
}

impl Discoverer<'_> {
    pub fn discover(&self) -> Discovery {
        let client = Client::builder()
            .timeout(LISTING_FETCH_TIMEOUT)
            .build()
            .ok();
        let mut found = Discovery::default();
        for id in self.catalog.loader_order() {
            self.discover_row(client.as_ref(), id, &mut found);
        }
        found
    }

    fn discover_row(&self, client: Option<&Client>, id: &str, out: &mut Discovery) {
        let Some(mut target) = self.target(id) else {
            return;
        };
        let stored = (self.stored)(self.catalog.credential_key(id)).or_else(|| (self.stored)(id));
        let Some(credential) =
            self.catalog
                .lookup_credential(self.environment, stored.as_ref(), id)
        else {
            return;
        };
        let Ok(headers) = self.catalog.resolve_headers(self.environment, id) else {
            return;
        };
        target.headers = headers;
        let models = match fetch_listing(client, &target, &credential.key) {
            Ok(body) => parse_model_listing(&body).unwrap_or_default(),
            Err(None) => Vec::new(),
            Err(Some(refused)) => {
                if refused.key {
                    out.key_refused.push(id.to_owned());
                }
                if self.catalog.offering(id) == "coding_plan" {
                    return;
                }
                Vec::new()
            }
        };
        if models.is_empty() {
            let declared = self.catalog.provider(id).map_or(&[][..], |row| &row.models);
            for model in declared {
                let found = DiscoveredModel {
                    id: model.id.clone(),
                    ..DiscoveredModel::default()
                };
                out.models.push(self.listed_model(&target, &found, false));
            }
            return;
        }
        for model in models
            .iter()
            .filter(|model| id != "command-code" || model.chat_endpoint)
        {
            out.models.push(self.listed_model(&target, model, true));
        }
    }

    fn target(&self, id: &str) -> Option<ListingTarget> {
        let region = self.catalog.resolve_region(self.environment, id);
        catalog_target(self.catalog, id, &region)
    }

    fn listed_model(
        &self,
        target: &ListingTarget,
        found: &DiscoveredModel,
        discovered: bool,
    ) -> ListedModel {
        let row = self.catalog.provider(&target.id);
        let declared = row.and_then(|row| row.models.iter().find(|model| model.id == found.id));
        let figure = |value: i64| u32::try_from(value).unwrap_or(0);
        let first = |values: [u32; 3], fallback: u32| {
            values
                .into_iter()
                .find(|value| *value != 0)
                .unwrap_or(fallback)
        };
        let name = match declared {
            _ if !found.name.is_empty() => found.name.clone(),
            Some(declared) if !declared.name.is_empty() => declared.name.clone(),
            _ => found.id.clone(),
        };
        let context_window = first(
            [
                found.context_window,
                declared.map_or(0, |model| figure(model.context_window)),
                row.map_or(0, |row| figure(row.context_window)),
            ],
            LISTING_CONTEXT_WINDOW,
        );
        let max_tokens = first(
            [
                found.max_tokens,
                declared.map_or(0, |model| figure(model.max_tokens)),
                row.map_or(0, |row| figure(row.max_tokens)),
            ],
            LISTING_MAX_TOKENS,
        );
        let api = match row {
            Some(row) if row.first_implemented_wire() == target.wire => self
                .catalog
                .wire_for_model(&target.id, &found.id)
                .to_owned(),
            _ => target.wire.clone(),
        };
        ListedModel {
            model: Model {
                id: found.id.clone(),
                api,
                provider: target.id.clone(),
                base_url: Some(target.base_url.clone()),
                reasoning: found.reasoning == Some(true),
                max_tokens,
                ..Model::default()
            },
            name,
            context_window,
            image_input: found.image_input == Some(true),
            discovered,
        }
    }
}

fn catalog_target(catalog: &Catalog, id: &str, region: &str) -> Option<ListingTarget> {
    let wire = catalog.wires(id).iter().find(|wire| {
        LOADER_WIRES.contains(&wire.as_str()) && catalog.request_url(id, wire, region).is_some()
    })?;
    Some(ListingTarget {
        id: id.to_owned(),
        wire: wire.clone(),
        base_url: catalog.base_url(id, wire, region)?.to_owned(),
        models_url: catalog.models_url(id, region)?,
        headers: BTreeMap::new(),
    })
}

fn fetch_listing(
    client: Option<&Client>,
    target: &ListingTarget,
    token: &str,
) -> Result<Vec<u8>, Option<Refusal>> {
    let client = client.ok_or(None)?;
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    let credential = match target.wire.as_str() {
        _ if token.is_empty() => Vec::new(),
        "anthropic-messages" => vec![
            ("x-api-key", token.to_owned()),
            ("anthropic-version", "2023-06-01".to_owned()),
        ],
        _ => vec![("authorization", bearer_value(token))],
    };
    let catalogued = target
        .headers
        .iter()
        .map(|(name, value)| (name.as_str(), value.clone()));
    for (name, value) in credential.into_iter().chain(catalogued) {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| None)?;
        let value = HeaderValue::from_str(&value).map_err(|_| None)?;
        headers.entry(name).or_insert(value);
    }
    let response = client
        .get(&target.models_url)
        .headers(headers)
        .send()
        .map_err(|_| None)?;
    match response.status().as_u16() {
        200 => {}
        401 | 403 => return Err(Some(Refusal { key: true })),
        402 => return Err(Some(Refusal { key: false })),
        _ => return Err(None),
    }
    let mut body = Vec::new();
    response
        .take(MAX_LISTING_BYTES as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|_| None)?;
    if body.len() > MAX_LISTING_BYTES {
        return Err(None);
    }
    Ok(body)
}
