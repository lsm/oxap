use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use oxap_provider::{Discoverer, Discovery};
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
        api_key: Some("sk-oap-stored".into()),
        oauth_access: None,
    })
}

fn discover(catalog: &Catalog, environment: &[EnvironmentValue]) -> Discovery {
    Discoverer {
        catalog,
        environment,
        stored: &no_store,
    }
    .discover()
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
        &env(&[("XIAOMI_API_KEY", "sk-oap-shared")]),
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
        &env(&[("XIAOMI_API_KEY", "sk-oap-shared")]),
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
        &env(&[("KIMI_API_KEY", "sk-oap-kimi")]),
    );
    assert_eq!(found, Discovery::default());
}

#[test]
fn an_outage_with_no_cache_falls_back_to_the_declared_models_and_row_figures() {
    let server = Server::new(&[("kimi-china", status(500))]);
    let found = discover(
        &server.catalog(&["kimi"]),
        &env(&[("KIMI_API_KEY", "sk-oap-kimi")]),
    );
    assert_eq!(keys(&found), ["kimi/kimi-k2.7-code"]);
    let listed = &found.models[0];
    assert!(!listed.discovered);
    assert_eq!(listed.name, "Kimi K2.7 Code");
    assert_eq!(
        (listed.context_window, listed.model.max_tokens),
        (262_144, 16_384)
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
    };
    let mut listed = keys(&discoverer.discover());
    listed.sort();
    assert_eq!(
        listed,
        ["opencode-go/glm-5.3", "opencode-zen/deepseek-v4.1-flash"]
    );
    *held.lock().unwrap() = false;
    assert!(keys(&discoverer.discover()).is_empty());
}

#[test]
fn the_listing_request_carries_the_wires_credential_header() {
    let server = Server::new(&[
        ("minimax-coding-plan", listing_of(&["MiniMax-M3"])),
        ("openrouter", listing_of(&["openrouter/auto"])),
    ]);
    let environment = env(&[
        ("MINIMAX_API_KEY", "sk-oap-minimax"),
        ("OPENROUTER_API_KEY", "sk-oap-router"),
    ]);
    let found = discover(
        &server.catalog(&["minimax-coding-plan", "openrouter"]),
        &environment,
    );
    let anthropic = server.head("minimax-coding-plan");
    assert!(
        anthropic.contains("x-api-key: sk-oap-minimax\r\n")
            && anthropic.contains("anthropic-version: 2023-06-01\r\n")
    );
    assert!(!anthropic.contains("authorization:"));
    let openai = server.head("openrouter");
    assert!(
        openai.contains("authorization: bearer sk-oap-router\r\n")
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
    }
    .discover();
    assert_eq!(keys(&found), ["command-code/chat"]);
}

#[test]
fn a_refused_pay_as_you_go_row_is_kept_and_named_key_refused() {
    let server = Server::new(&[("kimi-china", status(401))]);
    let environment = env(&[("KIMI_API_KEY", "sk-oap-kimi")]);
    let plan = discover(&server.catalog(&["kimi"]), &environment);
    assert_eq!(
        (keys(&plan), plan.key_refused),
        (Vec::<String>::new(), vec!["kimi".to_owned()])
    );
    let server = Server::new(&[("deepseek", status(403))]);
    let environment = env(&[("DEEPSEEK_API_KEY", "sk-oap-deepseek")]);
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
    let environment = env(&[("KIMI_API_KEY", "sk-oap-kimi"), ("KIMI_REGION", "moonshot")]);
    let found = discover(&server.catalog(&["kimi"]), &environment);
    assert_eq!(keys(&found), ["kimi/kimi-k2.7"]);
    assert_eq!(
        (server.hits("kimi-global"), server.hits("kimi-china")),
        (1, 0)
    );
}
