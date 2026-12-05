use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use oxap_provider::{Discoverer, Discovery, DiscoveryMode, ListingCache};
use oxap_provider_catalog::{Catalog, EnvironmentValue, StoredCredential};

#[derive(Default)]
struct State {
    answers: HashMap<String, (u16, String)>,
    hits: HashMap<String, usize>,
    heads: HashMap<String, String>,
    paths: HashMap<String, String>,
}

struct Server {
    url: String,
    state: Arc<Mutex<State>>,
}

impl Server {
    fn new(answers: &[(&str, (u16, String))]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(State::default()));
        for (id, answer) in answers {
            state
                .lock()
                .unwrap()
                .answers
                .insert((*id).into(), answer.clone());
        }
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut data = Vec::new();
                let mut buffer = [0; 4096];
                while !data.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read = stream.read(&mut buffer).unwrap_or(0);
                    if read == 0 {
                        break;
                    }
                    data.extend_from_slice(&buffer[..read]);
                }
                let head = String::from_utf8_lossy(&data).to_string();
                let path = head.split(' ').nth(1).unwrap_or("").to_owned();
                let id = path
                    .trim_start_matches('/')
                    .split('/')
                    .next()
                    .unwrap_or("")
                    .to_owned();
                let mut state = shared.lock().unwrap();
                *state.hits.entry(id.clone()).or_default() += 1;
                state.heads.insert(id.clone(), head.to_ascii_lowercase());
                state.paths.insert(id.clone(), path);
                let (status, body) = state
                    .answers
                    .get(&id)
                    .cloned()
                    .unwrap_or((404, String::new()));
                drop(state);
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        Self { url, state }
    }

    fn answer(&self, id: &str, answer: (u16, String)) {
        self.state.lock().unwrap().answers.insert(id.into(), answer);
    }

    fn hits(&self, id: &str) -> usize {
        self.state
            .lock()
            .unwrap()
            .hits
            .get(id)
            .copied()
            .unwrap_or(0)
    }

    fn head(&self, id: &str) -> String {
        self.state
            .lock()
            .unwrap()
            .heads
            .get(id)
            .cloned()
            .unwrap_or_default()
    }

    fn path(&self, id: &str) -> String {
        self.state
            .lock()
            .unwrap()
            .paths
            .get(id)
            .cloned()
            .unwrap_or_default()
    }

    fn catalog(&self, ids: &[&str]) -> Catalog {
        let mut catalog = Catalog::embedded().clone();
        catalog
            .providers
            .retain(|row| ids.contains(&row.id.as_str()));
        for row in &mut catalog.providers {
            for endpoint in &mut row.endpoints {
                endpoint.base_url = format!("{}/{}", self.url, row.id);
                if !endpoint.region.is_empty() {
                    endpoint.base_url += &format!("-{}", endpoint.region);
                }
                if endpoint.carries_version {
                    endpoint.base_url += "/v1";
                }
            }
        }
        catalog
    }
}

fn listing_of(ids: &[&str]) -> (u16, String) {
    let entries: Vec<String> = ids
        .iter()
        .map(|id| format!(r#"{{"id":"{id}","object":"model"}}"#))
        .collect();
    (
        200,
        format!(r#"{{"object":"list","data":[{}]}}"#, entries.join(",")),
    )
}

fn status(code: u16) -> (u16, String) {
    (code, String::new())
}

fn keys(found: &Discovery) -> Vec<String> {
    found
        .models
        .iter()
        .map(|model| format!("{}/{}", model.model.provider, model.model.id))
        .collect()
}

fn env(pairs: &[(&str, &str)]) -> Vec<EnvironmentValue> {
    pairs
        .iter()
        .map(|(name, value)| EnvironmentValue::new(*name, *value))
        .collect()
}

fn no_store(_: &str) -> Option<StoredCredential> {
    None
}

fn stored_key(_: &str) -> Option<StoredCredential> {
    Some(StoredCredential {
        api_key: Some("sk-oxap-stored".into()),
        oauth_access: None,
    })
}

fn cache(dir: &Path) -> ListingCache {
    ListingCache {
        dir: Some(dir.to_path_buf()),
    }
}

fn age(path: &Path) {
    let old = SystemTime::now() - Duration::from_secs(48 * 60 * 60);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(old)
        .unwrap();
}

fn discover_with(
    catalog: &Catalog,
    environment: &[EnvironmentValue],
    cache: ListingCache,
    mode: DiscoveryMode,
) -> Discovery {
    Discoverer {
        catalog,
        environment,
        stored: &no_store,
        cache,
    }
    .discover(mode)
}

fn discover(catalog: &Catalog, environment: &[EnvironmentValue]) -> Discovery {
    discover_with(
        catalog,
        environment,
        ListingCache::default(),
        DiscoveryMode::AllowCache,
    )
}

const XIAOMI_ROWS: [&str; 4] = [
    "xiaomi-token-plan-cn",
    "xiaomi-token-plan-sgp",
    "xiaomi-token-plan-ams",
    "xiaomi",
];

#[test]
fn a_key_without_a_plan_leaves_only_the_pay_as_you_go_row() {
    let server = Server::new(&[
        ("xiaomi-token-plan-cn", status(401)),
        ("xiaomi-token-plan-sgp", status(403)),
        ("xiaomi-token-plan-ams", status(401)),
        ("xiaomi", listing_of(&["mimo-v2"])),
    ]);
    let found = discover(
        &server.catalog(&XIAOMI_ROWS),
        &env(&[("XIAOMI_API_KEY", "sk-oxap-shared")]),
    );
    assert_eq!(keys(&found), ["xiaomi/mimo-v2"]);
    assert_eq!(found.key_refused, XIAOMI_ROWS[..3]);
}

#[test]
fn a_key_with_a_plan_keeps_both_rows_plan_first() {
    let server = Server::new(&[
        ("xiaomi-token-plan-cn", listing_of(&["mimo-plan"])),
        ("xiaomi-token-plan-sgp", status(401)),
        ("xiaomi-token-plan-ams", status(401)),
        ("xiaomi", listing_of(&["mimo-v2"])),
    ]);
    let found = discover(
        &server.catalog(&XIAOMI_ROWS),
        &env(&[("XIAOMI_API_KEY", "sk-oxap-shared")]),
    );
    assert_eq!(
        keys(&found),
        ["xiaomi-token-plan-cn/mimo-plan", "xiaomi/mimo-v2"]
    );
}

#[test]
fn a_402_drops_a_plan_without_calling_the_key_refused() {
    let server = Server::new(&[("kimi-china", status(402))]);
    let found = discover(
        &server.catalog(&["kimi"]),
        &env(&[("KIMI_API_KEY", "sk-oxap-kimi")]),
    );
    assert_eq!(found, Discovery::default());
}

#[test]
fn an_outage_with_no_cache_falls_back_to_the_declared_models_and_row_figures() {
    let server = Server::new(&[("kimi-china", status(500))]);
    let found = discover(
        &server.catalog(&["kimi"]),
        &env(&[("KIMI_API_KEY", "sk-oxap-kimi")]),
    );
    assert_eq!(keys(&found), ["kimi/kimi-k2.7-code"]);
    let listed = &found.models[0];
    assert!(!listed.discovered);
    assert_eq!(listed.name, "Kimi K2.7 Code");
    assert_eq!(
        (
            listed.context_window,
            listed.model.context_window,
            listed.model.max_tokens
        ),
        (262_144, 262_144, 16_384)
    );
}

#[test]
fn one_stored_opencode_credential_lists_both_offerings_and_removing_it_lists_neither() {
    let server = Server::new(&[
        ("opencode-go", listing_of(&["glm-5.3"])),
        ("opencode-zen", listing_of(&["deepseek-v4.1-flash"])),
    ]);
    let catalog = server.catalog(&["opencode-go", "opencode-zen"]);
    let held = Mutex::new(true);
    let stored =
        |id: &str| (id == "opencode" && *held.lock().unwrap()).then(|| stored_key(id).unwrap());
    let discoverer = Discoverer {
        catalog: &catalog,
        environment: &[],
        stored: &stored,
        cache: ListingCache::default(),
    };
    let mut listed = keys(&discoverer.discover(DiscoveryMode::ForceFetch));
    listed.sort();
    assert_eq!(
        listed,
        ["opencode-go/glm-5.3", "opencode-zen/deepseek-v4.1-flash"]
    );
    *held.lock().unwrap() = false;
    assert!(keys(&discoverer.discover(DiscoveryMode::ForceFetch)).is_empty());
}

#[test]
fn the_listing_request_carries_the_wires_credential_header() {
    let server = Server::new(&[
        ("minimax-coding-plan", listing_of(&["MiniMax-M3"])),
        ("openrouter", listing_of(&["openrouter/auto"])),
    ]);
    let environment = env(&[
        ("MINIMAX_API_KEY", "sk-oxap-minimax"),
        ("OPENROUTER_API_KEY", "sk-oxap-router"),
    ]);
    let found = discover(
        &server.catalog(&["minimax-coding-plan", "openrouter"]),
        &environment,
    );
    let anthropic = server.head("minimax-coding-plan");
    assert!(
        anthropic.contains("x-api-key: sk-oxap-minimax\r\n")
            && anthropic.contains("anthropic-version: 2023-06-01\r\n")
    );
    assert!(!anthropic.contains("authorization:"));
    let openai = server.head("openrouter");
    assert!(
        openai.contains("authorization: bearer sk-oxap-router\r\n")
            && openai.contains("accept: application/json\r\n")
    );
    assert!(!openai.contains("x-api-key:"));
    assert_eq!(
        (
            server.path("minimax-coding-plan"),
            server.path("openrouter")
        ),
        (
            "/minimax-coding-plan/v1/models".to_owned(),
            "/openrouter/v1/models".to_owned()
        )
    );
    let wires: Vec<&str> = found
        .models
        .iter()
        .map(|model| model.model.api.as_str())
        .collect();
    assert_eq!(wires, ["anthropic-messages", "openai-completions"]);
}

#[test]
fn a_row_without_a_credential_is_not_probed() {
    let server = Server::new(&[("openrouter", listing_of(&["openrouter/auto"]))]);
    let found = discover(&server.catalog(&["openrouter"]), &[]);
    assert_eq!(
        (server.hits("openrouter"), found),
        (0, Discovery::default())
    );
}

#[test]
fn command_code_discovers_only_chat_completion_models() {
    let server = Server::new(&[(
        "command-code",
        (200, r#"{"data":[{"id":"chat","supported_endpoints":["/chat/completions"]},{"id":"messages","supported_endpoints":["/messages"]},{"id":"unknown"}]}"#.into()),
    )]);
    let found = Discoverer {
        catalog: &server.catalog(&["command-code"]),
        environment: &[],
        stored: &stored_key,
        cache: ListingCache::default(),
    }
    .discover(DiscoveryMode::ForceFetch);
    assert_eq!(keys(&found), ["command-code/chat"]);
}

#[test]
fn a_refused_pay_as_you_go_row_is_kept_and_named_key_refused() {
    let server = Server::new(&[("kimi-china", status(401))]);
    let environment = env(&[("KIMI_API_KEY", "sk-oxap-kimi")]);
    let plan = discover(&server.catalog(&["kimi"]), &environment);
    assert_eq!(
        (keys(&plan), plan.key_refused),
        (Vec::<String>::new(), vec!["kimi".to_owned()])
    );
    let server = Server::new(&[("deepseek", status(403))]);
    let environment = env(&[("DEEPSEEK_API_KEY", "sk-oxap-deepseek")]);
    let mut catalog = server.catalog(&["deepseek"]);
    catalog.providers[0].models = vec![oxap_provider_catalog::Model {
        id: "deepseek-v4-pro".into(),
        ..Default::default()
    }];
    let found = discover(&catalog, &environment);
    assert_eq!(keys(&found), ["deepseek/deepseek-v4-pro"]);
    assert_eq!(found.key_refused, ["deepseek"]);
}

#[test]
fn the_kimi_listing_follows_its_region() {
    let server = Server::new(&[("kimi-global", listing_of(&["kimi-k2.7"]))]);
    let environment = env(&[
        ("KIMI_API_KEY", "sk-oxap-kimi"),
        ("KIMI_REGION", "moonshot"),
    ]);
    let found = discover(&server.catalog(&["kimi"]), &environment);
    assert_eq!(keys(&found), ["kimi/kimi-k2.7"]);
    assert_eq!(
        (server.hits("kimi-global"), server.hits("kimi-china")),
        (1, 0)
    );
}

#[test]
fn an_outage_keeps_the_plan_on_its_stale_cached_list() {
    let server = Server::new(&[
        ("xiaomi-token-plan-cn", status(502)),
        ("xiaomi-token-plan-sgp", status(401)),
        ("xiaomi-token-plan-ams", status(401)),
        ("xiaomi", listing_of(&["mimo-v2"])),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let stale = dir.path().join("catalog-xiaomi-token-plan-cn.json");
    fs::write(&stale, listing_of(&["mimo-cached"]).1).unwrap();
    age(&stale);
    let found = discover_with(
        &server.catalog(&XIAOMI_ROWS),
        &env(&[("XIAOMI_API_KEY", "sk-oxap-shared")]),
        cache(dir.path()),
        DiscoveryMode::AllowCache,
    );
    assert_eq!(
        keys(&found),
        ["xiaomi-token-plan-cn/mimo-cached", "xiaomi/mimo-v2"]
    );
    assert_eq!(server.hits("xiaomi-token-plan-cn"), 1);
}

#[test]
fn a_refused_pay_as_you_go_row_falls_back_to_its_cached_list() {
    let server = Server::new(&[("deepseek", status(401))]);
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("catalog-deepseek.json"),
        listing_of(&["deepseek-v4-pro"]).1,
    )
    .unwrap();
    let found = discover_with(
        &server.catalog(&["deepseek"]),
        &env(&[("DEEPSEEK_API_KEY", "sk-oxap-deepseek")]),
        cache(dir.path()),
        DiscoveryMode::ForceFetch,
    );
    assert_eq!(keys(&found), ["deepseek/deepseek-v4-pro"]);
    assert_eq!(found.key_refused, ["deepseek"]);
}

#[test]
fn a_fresh_listing_is_served_without_a_fetch_until_a_forced_refresh() {
    let server = Server::new(&[("deepseek", listing_of(&["deepseek-v4-flash"]))]);
    let dir = tempfile::tempdir().unwrap();
    let catalog = server.catalog(&["deepseek"]);
    let environment = env(&[("DEEPSEEK_API_KEY", "sk-oxap-deepseek")]);
    let first = discover_with(
        &catalog,
        &environment,
        cache(dir.path()),
        DiscoveryMode::AllowCache,
    );
    server.answer("deepseek", listing_of(&["deepseek-v4-pro"]));
    let second = discover_with(
        &catalog,
        &environment,
        cache(dir.path()),
        DiscoveryMode::AllowCache,
    );
    assert_eq!((server.hits("deepseek"), keys(&second)), (1, keys(&first)));
    let forced = discover_with(
        &catalog,
        &environment,
        cache(dir.path()),
        DiscoveryMode::ForceFetch,
    );
    assert_eq!(
        (server.hits("deepseek"), keys(&forced)),
        (2, vec!["deepseek/deepseek-v4-pro".to_owned()])
    );
}

#[test]
fn a_stored_key_refusal_is_remembered_until_a_forced_refresh_succeeds() {
    let server = Server::new(&[("minimax-coding-plan", status(401))]);
    let catalog = server.catalog(&["minimax-coding-plan"]);
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("catalog-minimax-coding-plan.refused");
    let discoverer = Discoverer {
        catalog: &catalog,
        environment: &[],
        stored: &stored_key,
        cache: cache(dir.path()),
    };
    let first = discoverer.discover(DiscoveryMode::AllowCache);
    assert!(first.models.is_empty());
    assert_eq!(first.key_refused, ["minimax-coding-plan"]);
    assert_eq!(fs::read_to_string(&marker).unwrap(), "key");
    server.answer("minimax-coding-plan", listing_of(&["MiniMax-M3"]));
    assert_eq!(discoverer.discover(DiscoveryMode::AllowCache), first);
    assert_eq!(server.hits("minimax-coding-plan"), 1);
    let forced = discoverer.discover(DiscoveryMode::ForceFetch);
    assert_eq!(keys(&forced), ["minimax-coding-plan/MiniMax-M3"]);
    assert!(!marker.exists());
}

#[test]
fn an_environment_key_refusal_is_not_remembered() {
    let server = Server::new(&[("minimax-coding-plan", status(401))]);
    let catalog = server.catalog(&["minimax-coding-plan"]);
    let environment = env(&[("MINIMAX_API_KEY", "sk-oxap-env")]);
    let dir = tempfile::tempdir().unwrap();
    discover_with(
        &catalog,
        &environment,
        cache(dir.path()),
        DiscoveryMode::AllowCache,
    );
    discover_with(
        &catalog,
        &environment,
        cache(dir.path()),
        DiscoveryMode::AllowCache,
    );
    assert_eq!(server.hits("minimax-coding-plan"), 2);
    assert!(!dir
        .path()
        .join("catalog-minimax-coding-plan.refused")
        .exists());
}

#[test]
fn an_environment_key_probes_past_a_stored_keys_refusal() {
    let server = Server::new(&[("minimax-coding-plan", listing_of(&["MiniMax-M3"]))]);
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("catalog-minimax-coding-plan.refused"),
        "key",
    )
    .unwrap();
    let found = discover_with(
        &server.catalog(&["minimax-coding-plan"]),
        &env(&[("MINIMAX_API_KEY", "sk-oxap-env")]),
        cache(dir.path()),
        DiscoveryMode::AllowCache,
    );
    assert_eq!(keys(&found), ["minimax-coding-plan/MiniMax-M3"]);
    assert!(found.key_refused.is_empty());
}

#[test]
fn a_stale_stored_refusal_stays_dropped_when_the_reprobe_fails() {
    let server = Server::new(&[("kimi-china", status(500))]);
    let catalog = server.catalog(&["kimi"]);
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("catalog-kimi-china.refused");
    fs::write(&marker, "key").unwrap();
    age(&marker);
    let found = Discoverer {
        catalog: &catalog,
        environment: &[],
        stored: &stored_key,
        cache: cache(dir.path()),
    }
    .discover(DiscoveryMode::AllowCache);
    assert_eq!(server.hits("kimi-china"), 1);
    assert!(found.models.is_empty());
}

#[test]
fn a_regional_listing_is_cached_under_its_region() {
    let server = Server::new(&[("kimi-global", listing_of(&["kimi-k2.7"]))]);
    let dir = tempfile::tempdir().unwrap();
    let environment = env(&[
        ("KIMI_API_KEY", "sk-oxap-kimi"),
        ("KIMI_REGION", "moonshot"),
    ]);
    discover_with(
        &server.catalog(&["kimi"]),
        &environment,
        cache(dir.path()),
        DiscoveryMode::AllowCache,
    );
    assert!(dir.path().join("catalog-kimi-global.json").is_file());
}

#[test]
fn a_deepseek_base_override_moves_the_listing_to_the_completions_wire() {
    let server = Server::new(&[("relay", listing_of(&["deepseek-v4-pro"]))]);
    let environment = env(&[
        ("DEEPSEEK_API_KEY", "sk-oxap-deepseek"),
        ("DEEPSEEK_BASE_URL", &format!("{}/relay/v1/", server.url)),
    ]);
    let found = discover(&server.catalog(&["deepseek"]), &environment);
    assert_eq!(server.path("relay"), "/relay/v1/models");
    assert_eq!(keys(&found), ["deepseek/deepseek-v4-pro"]);
    assert_eq!(found.models[0].model.api, "openai-completions");
    assert_eq!(
        found.models[0].model.base_url.as_deref(),
        Some(format!("{}/relay", server.url).as_str())
    );
}

#[test]
fn the_oxap_global_base_url_moves_every_listing() {
    let server = Server::new(&[("global", listing_of(&["openrouter/auto"]))]);
    let environment = env(&[
        ("OPENROUTER_API_KEY", "sk-oxap-router"),
        ("OXAP_BASE_URL", &format!("{}/global/", server.url)),
    ]);
    let found = discover(&server.catalog(&["openrouter"]), &environment);
    assert_eq!(server.path("global"), "/global/v1/models");
    assert_eq!(
        found.models[0].model.base_url.as_deref(),
        Some(format!("{}/global", server.url).as_str())
    );
}
