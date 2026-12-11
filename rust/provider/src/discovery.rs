use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use oxap_provider_catalog::{
    global_base_url, models_url_for_base, normalize_versioned_base_url, overridden_wire,
    uses_versioned_route, Catalog, Credential, EnvironmentValue, Source, StoredCredential,
    LOADER_WIRES,
};
use reqwest::blocking::Client;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, ACCEPT_ENCODING};
use serde_json::{Map, Value};

use crate::{
    bearer_value, home_listing_cache, is_oauth_token, models_dev, parse_model_listing,
    DiscoveredModel, ListingCache, Model, LISTING_MAX_AGE, MAX_LISTING_BYTES,
};

pub const LISTING_FETCH_TIMEOUT: Duration = Duration::from_secs(20);
const LISTING_CONTEXT_WINDOW: u32 = 128_000;
const LISTING_MAX_TOKENS: u32 = 8_192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoveryMode {
    AllowCache,
    ForceFetch,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListedModel {
    pub model: Model,
    pub name: String,
    pub context_window: u32,
    pub image_input: bool,
    pub discovered: bool,
    pub published: Map<String, Value>,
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
    pub cache: ListingCache,
}

struct ListingTarget {
    id: String,
    wire: String,
    base_url: String,
    models_url: String,
    region: String,
    headers: BTreeMap<String, String>,
}

#[derive(Default)]
struct Listing {
    models: Vec<DiscoveredModel>,
    fetched: bool,
    key_refused: bool,
}

#[derive(Clone, Copy)]
struct Refusal {
    key: bool,
}

impl Discoverer<'_> {
    pub fn discover(&self, mode: DiscoveryMode) -> Discovery {
        let client = Client::builder()
            .timeout(LISTING_FETCH_TIMEOUT)
            .build()
            .ok();
        let mut found = Discovery::default();
        let metadata = OnceCell::new();
        let models_dev = || {
            metadata
                .get_or_init(|| {
                    let home = self
                        .environment
                        .iter()
                        .find(|entry| entry.name == "HOME" && !entry.value.is_empty())?;
                    let cache = home_listing_cache(Path::new(&home.value));
                    models_dev::load(&cache)
                })
                .as_ref()
        };
        for id in self.catalog.loader_order() {
            self.discover_row(client.as_ref(), id, mode, &models_dev, &mut found);
        }
        found
    }

    fn discover_row<'a>(
        &self,
        client: Option<&Client>,
        id: &str,
        mode: DiscoveryMode,
        models_dev: &impl Fn() -> Option<&'a Value>,
        out: &mut Discovery,
    ) {
        let Some(mut target) = self.target(id) else {
            return;
        };
        let stored = (self.stored)(self.catalog.credential_key(id)).or_else(|| (self.stored)(id));
        let withheld = self
            .catalog
            .provider(id)
            .is_some_and(|row| row.withholds_stored);
        let found = self
            .catalog
            .lookup_credential(self.environment, stored.as_ref(), id);
        let Some(credential) = found.or_else(|| {
            withheld.then(|| Credential {
                key: String::new(),
                source: Source::None,
                name: id.into(),
            })
        }) else {
            return;
        };
        if id == "anthropic"
            && credential.source == Source::OAuth
            && !self.catalog.matches_oauth_base_url(id, &target.base_url)
        {
            return;
        }
        let Ok(headers) = self.catalog.resolve_headers(self.environment, id) else {
            return;
        };
        target.headers = headers;
        let honour = credential.source == Source::Stored;
        let (models, key_refused, dropped) =
            self.discover_target(client, &target, &credential.key, mode, honour);
        if key_refused {
            out.key_refused.push(id.to_owned());
        }
        if dropped {
            return;
        }
        let anthropic = id == "anthropic";
        let published = self
            .catalog
            .provider(id)
            .filter(|row| !row.models_dev.is_empty() && (anthropic || !models.is_empty()))
            .and_then(|row| models_dev()?.get(&row.models_dev)?.get("models"));
        let figures = anthropic || models.iter().any(models_dev::lacks_figures);
        let mut append = |model: &DiscoveredModel, discovered| {
            let mut listed = self.listed_model(&target, model, discovered);
            if let Some(published) = published {
                listed.published = models_dev::facts(published, &model.id, anthropic, figures);
            }
            out.models.push(listed);
        };
        if models.is_empty() {
            let declared = self.catalog.provider(id).map_or(&[][..], |row| &row.models);
            for model in declared {
                let found = DiscoveredModel {
                    id: model.id.clone(),
                    ..DiscoveredModel::default()
                };
                append(&found, false);
            }
            return;
        }
        for model in models
            .iter()
            .filter(|model| id != "command-code" || model.chat_endpoint)
        {
            append(model, true);
        }
    }

    pub fn custom_listing(&self, id: &str) -> Option<Vec<DiscoveredModel>> {
        let endpoint = self.catalog.endpoints(id).first()?;
        let stored = (self.stored)(id);
        let credential = self
            .catalog
            .lookup_credential(self.environment, stored.as_ref(), id);
        let target = ListingTarget {
            id: id.to_owned(),
            wire: endpoint.wire.clone(),
            base_url: endpoint.base_url.clone(),
            models_url: models_url_for_base(
                &endpoint.base_url,
                "/v1/models",
                endpoint.carries_version,
                false,
            ),
            region: String::new(),
            headers: self.catalog.resolve_headers(self.environment, id).ok()?,
        };
        let client = Client::builder().timeout(LISTING_FETCH_TIMEOUT).build();
        let token = credential
            .map(|credential| credential.key)
            .unwrap_or_default();
        let body = fetch_listing(client.ok().as_ref(), &target, &token).ok()?;
        parse_model_listing(&body)
            .ok()
            .filter(|models| !models.is_empty())
    }

    pub fn catalog_model(&self, id: &str, wire: &str, model_id: &str) -> Option<ListedModel> {
        if !self
            .catalog
            .wires(id)
            .iter()
            .any(|declared| declared == wire)
        {
            return None;
        }
        let region = self.catalog.resolve_region(self.environment, id);
        let fixed = self.catalog.base_url(id, wire, &region)?;
        let given = self.base_override(id, wire);
        let target = ListingTarget {
            id: id.to_owned(),
            wire: wire.to_owned(),
            base_url: if given.is_empty() {
                fixed.to_owned()
            } else {
                given
            },
            models_url: String::new(),
            region,
            headers: BTreeMap::new(),
        };
        let found = DiscoveredModel {
            id: model_id.to_owned(),
            ..DiscoveredModel::default()
        };
        Some(self.listed_model(&target, &found, false))
    }

    fn target(&self, id: &str) -> Option<ListingTarget> {
        let region = self.catalog.resolve_region(self.environment, id);
        let moved = overridden_wire(id);
        let overridden = self.catalog.endpoints(id).iter().any(|endpoint| {
            endpoint.wire == moved && endpoint.catalogued_carries_version.is_some()
        });
        let wanted = if overridden { moved } else { "" };
        let mut target = catalog_target(self.catalog, id, &region, wanted)?;
        let mut base = self.base_override(id, &target.wire);
        if base.is_empty() || base == target.base_url {
            return Some(target);
        }
        if !moved.is_empty() && moved != target.wire {
            if let Some(retargeted) = catalog_target(self.catalog, id, &region, moved) {
                target = retargeted;
                base = self.base_override(id, &target.wire);
            }
        }
        let carries = self.catalog.carries_version(id, &target.base_url);
        target.models_url =
            models_url_for_base(&base, self.catalog.models_endpoint(id), carries, true);
        target.base_url = base;
        Some(target)
    }

    fn base_override(&self, id: &str, wire: &str) -> String {
        let mut given = global_base_url(self.environment);
        if given.is_empty() {
            let name = self.catalog.first_base_url_env(id);
            if let Some(held) = self
                .environment
                .iter()
                .find(|held| !name.is_empty() && held.name == name)
            {
                given.clone_from(&held.value);
            }
        }
        if given.is_empty() || !uses_versioned_route(id, wire) {
            return given.trim_end_matches('/').to_owned();
        }
        normalize_versioned_base_url(&given).to_owned()
    }

    fn discover_target(
        &self,
        client: Option<&Client>,
        target: &ListingTarget,
        token: &str,
        mode: DiscoveryMode,
        honour: bool,
    ) -> (Vec<DiscoveredModel>, bool, bool) {
        let marker = listing_cache_name(target).replace(".json", ".refused");
        let marked = honour && self.cache.refusal_remembered(&marker);
        if marked && mode == DiscoveryMode::AllowCache && self.cache.fresh(&marker, LISTING_MAX_AGE)
        {
            return (Vec::new(), self.cache.remembered_key_refusal(&marker), true);
        }
        match self.cache_then_probe(client, target, token, mode, marked) {
            Err(refused) => {
                if honour {
                    self.cache.remember_refusal(&marker, refused.key);
                }
                (Vec::new(), refused.key, true)
            }
            Ok(found) => {
                if found.fetched && honour {
                    self.cache.forget(&marker);
                }
                let dropped = marked && !found.fetched;
                let models = if dropped { Vec::new() } else { found.models };
                (models, found.key_refused, dropped)
            }
        }
    }

    fn cache_then_probe(
        &self,
        client: Option<&Client>,
        target: &ListingTarget,
        token: &str,
        mode: DiscoveryMode,
        skip_cache: bool,
    ) -> Result<Listing, Refusal> {
        let name = listing_cache_name(target);
        if mode == DiscoveryMode::AllowCache && !skip_cache {
            if let Some(models) = self.cache.load(&name, Some(LISTING_MAX_AGE)) {
                return Ok(Listing {
                    models,
                    ..Listing::default()
                });
            }
        }
        let cached = || Listing {
            models: match skip_cache {
                true => Vec::new(),
                false => self.cache.load(&name, None).unwrap_or_default(),
            },
            ..Listing::default()
        };
        match fetch_listing(client, target, token) {
            Err(Some(refused)) if self.catalog.offering(&target.id) == "coding_plan" => {
                Err(refused)
            }
            Err(Some(refused)) => Ok(Listing {
                key_refused: refused.key,
                ..cached()
            }),
            Err(None) => Ok(cached()),
            Ok(body) => match parse_model_listing(&body) {
                Ok(models) if !models.is_empty() => {
                    self.cache.save(&name, &body);
                    Ok(Listing {
                        models,
                        fetched: true,
                        key_refused: false,
                    })
                }
                _ => Ok(cached()),
            },
        }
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
                compat: crate::compat::configured_proxy_compat(self.environment, &target.id),
                reasoning: found.reasoning == Some(true),
                context_window,
                max_tokens,
                ..Model::default()
            },
            name,
            context_window,
            image_input: found.image_input == Some(true),
            discovered,
            published: Map::new(),
        }
    }
}

fn catalog_target(
    catalog: &Catalog,
    id: &str,
    region: &str,
    wanted: &str,
) -> Option<ListingTarget> {
    let wire = catalog.wires(id).iter().find(|wire| {
        (wanted.is_empty() || *wire == wanted)
            && LOADER_WIRES.contains(&wire.as_str())
            && catalog.request_url(id, wire, region).is_some()
    })?;
    Some(ListingTarget {
        id: id.to_owned(),
        wire: wire.clone(),
        base_url: catalog.base_url(id, wire, region)?.to_owned(),
        models_url: catalog.models_url(id, region)?,
        region: region.to_owned(),
        headers: BTreeMap::new(),
    })
}

fn listing_cache_name(target: &ListingTarget) -> String {
    match target.region.as_str() {
        "" => format!("catalog-{}.json", target.id),
        region => format!("catalog-{}-{region}.json", target.id),
    }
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
        "anthropic-messages" if is_oauth_token(token) => vec![
            ("authorization", bearer_value(token)),
            ("anthropic-version", "2023-06-01".to_owned()),
            ("anthropic-beta", "oauth-2025-04-20".to_owned()),
        ],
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
