use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use oxap_auth::{AuthStore, ProviderAuth};
use oxap_inference_serve::{Runner, PROFILE, PROTOCOL, VERSION};
use oxap_provider_catalog::{Catalog, EnvironmentValue};
use oxap_serve::provider::{stored_environment, stored_runner, ProviderStdio};
use serde_json::{json, Value};

const LISTING: &str = r#"{"object":"list","data":[{"id":"deepseek-v4-pro","object":"model","context_length":128000,"max_output_tokens":8192}]}"#;

fn line(kind: &str, id: &str, payload: Value) -> String {
    json!({"protocol": PROTOCOL, "version": VERSION, "profile": PROFILE, "type": kind, "id": id, "payload": payload})
        .to_string()
}

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn served(environment: Vec<EnvironmentValue>, store: AuthStore, input: &[String]) -> Vec<Value> {
    replay(stored_runner(environment, store), input)
}

fn replay(runner: Runner, input: &[String]) -> Vec<Value> {
    let output = Shared::default();
    let input = std::io::Cursor::new(input.join("\n").into_bytes());
    let runner = Arc::new(runner);
    ProviderStdio::default()
        .serve(runner, input, output.clone())
        .unwrap();
    let held = output.0.lock().unwrap().clone();
    String::from_utf8(held)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn listing_provider() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut header = String::new();
            while reader.read_line(&mut header).is_ok_and(|read| read > 2) {
                header.clear();
            }
            let reply = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{LISTING}",
                LISTING.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    base
}

fn store(id: &str, key: &str) -> AuthStore {
    let mut store = AuthStore::default();
    store.providers.insert(
        id.into(),
        ProviderAuth::ApiKey {
            key: key.into(),
            region: None,
        },
    );
    store
}

#[test]
fn a_provider_whose_key_is_only_stored_is_described_with_its_listed_models() {
    let environment = vec![EnvironmentValue::new(
        "DEEPSEEK_BASE_URL",
        listing_provider(),
    )];
    let input = [
        line("provider.describe.request", "d1", json!({})),
        line(
            "provider.models.list.request",
            "m1",
            json!({"provider_id": "deepseek"}),
        ),
    ];
    let answers = served(environment, store("deepseek", "sk-stored"), &input);
    let described: Vec<_> = answers[0]["payload"]["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|provider| provider["id"].as_str().unwrap())
        .collect();
    assert!(described.contains(&"deepseek"), "{described:?}");
    assert_eq!(
        answers[1]["payload"]["models"][0]["model_ref"],
        "deepseek/openai-chat-completions@deepseek-v4-pro"
    );
}

#[test]
fn an_override_file_that_cannot_be_read_is_told_apart_from_a_missing_one() {
    let home = tempfile::tempdir().unwrap();
    let unreadable = || {
        let home = EnvironmentValue::new("HOME", home.path().to_str().unwrap());
        stored_runner(vec![home], AuthStore::default()).overrides_unreadable
    };
    let state = home.path().join(".oxap");
    let file = state.join("providers.json");
    assert!(!unreadable());
    std::fs::create_dir(&state).unwrap();
    assert!(!unreadable());
    std::fs::write(&file, "{\"overrides\": []}").unwrap();
    assert!(!unreadable());
    std::fs::write(&file, "{").unwrap();
    assert!(unreadable());
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert!(unreadable());
}

#[test]
fn a_create_for_a_provider_awaiting_its_models_names_whether_a_key_is_stored() {
    let environment = || {
        vec![EnvironmentValue::new(
            "ANTHROPIC_BASE_URL",
            "http://127.0.0.1:1",
        )]
    };
    let input = [line(
        "inference.create.request",
        "c1",
        json!({"model_ref": "anthropic/anthropic-messages@claude-sonnet-4-5",
            "messages": [{"role": "user", "content": "hi"}]}),
    )];
    let refusal =
        |store| served(environment(), store, &input)[0]["payload"]["error"]["code"].clone();
    assert_eq!(refusal(AuthStore::default()), "credential_missing");
    assert_eq!(
        refusal(store("anthropic", "sk-stored")),
        "provider_unavailable"
    );
}

fn kimi_endpoint(environment: &[(&str, &str)], stored: Option<ProviderAuth>) -> String {
    let catalog = Catalog::embedded();
    let environment = environment
        .iter()
        .map(|(name, value)| EnvironmentValue::new(*name, *value))
        .collect();
    let mut store = AuthStore::default();
    if let Some(auth) = stored {
        store.providers.insert("kimi".into(), auth);
    }
    let environment = stored_environment(catalog, environment, &store);
    let region = catalog.resolve_region(&environment, "kimi");
    catalog
        .base_url("kimi", "openai-completions", &region)
        .unwrap()
        .to_owned()
}

#[test]
fn a_stored_kimi_region_picks_the_endpoint_unless_the_environment_names_a_key_or_a_region() {
    let key = |region: Option<&str>| {
        Some(ProviderAuth::ApiKey {
            key: "sk-stored".into(),
            region: region.map(str::to_owned),
        })
    };
    let login = |data: &str| {
        Some(ProviderAuth::OAuth {
            refresh: String::new(),
            access: "sk-stored".into(),
            expires: i64::MAX,
            provider_data: Some(data.into()),
        })
    };
    let china = "https://api.kimi.com/coding";
    let global = "https://api.kimi.ai/coding";
    let cases = [
        (vec![], key(Some("global")), global),
        (vec![], login("region:global"), global),
        (vec![], key(None), china),
        (vec![], None, china),
        (vec![("KIMI_API_KEY", "sk-env")], key(Some("global")), china),
        (vec![("KIMI_REGION", "china")], key(Some("global")), china),
        (vec![("KIMI_REGION", "global")], key(Some("china")), global),
        (vec![("KIMI_REGION", "mars")], key(Some("global")), global),
        (
            vec![("KIMI_API_KEY", "sk-env"), ("KIMI_REGION", "mars")],
            key(Some("global")),
            china,
        ),
    ];
    for (environment, stored, want) in cases {
        let described = format!("{environment:?} {stored:?}");
        assert_eq!(kimi_endpoint(&environment, stored), want, "{described}");
    }
}

#[test]
fn usage_replays_a_plan_once_and_keeps_grant_headers_separate() {
    const BODY: &str =
        include_str!("../../../.claude/skills/verify/scripts/opencode-go-usage.json");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/usage", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        drop(listener);
        let mut input = BufReader::new(&stream);
        let mut line = String::new();
        while input.read_line(&mut line).unwrap() > 2 {
            line.clear();
        }
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{BODY}",
            BODY.len()
        )
        .unwrap();
    });
    let plan = "opencode-go";
    let mut catalog = Catalog::embedded().clone();
    catalog.providers.retain(|row| row.id == plan);
    catalog.providers[0].usage.as_mut().unwrap().url = url;
    let runner = Runner {
        catalog,
        stored: Some(Box::new(|_| {
            Some(oxap_provider_catalog::StoredCredential {
                api_key: Some("configured".into()),
                oauth_access: None,
            })
        })),
        now: Some(Arc::new(|| 1_000)),
        ..Runner::default()
    };
    let reference = runner.grants.bind(plan, "granted".into(), 5_000);
    runner.rates.observe(
        plan,
        "granted",
        [("x-ratelimit-remaining-requests", "2")],
        1_000,
    );
    let kind = "provider.usage.request";
    let frames = replay(
        runner,
        &[
            line(kind, "all", json!({})),
            line(kind, "one", json!({"provider_id": plan})),
            line(
                kind,
                "grant",
                json!({"provider_id": plan, "credential_ref": reference}),
            ),
        ],
    );
    assert_eq!(frames.len(), 3);
    let rows = |id: &str| {
        let reply = frames
            .iter()
            .find(|frame| frame["in_reply_to"] == id)
            .unwrap();
        assert_eq!(reply["type"], "provider.usage.response");
        let rows = reply["payload"]["providers"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["provider_id"], plan);
        assert_eq!(rows[0]["usage_status"], "ok");
        rows[0]["meters"].as_array().unwrap()
    };
    let meters = rows("all");
    assert_eq!(meters, rows("one"));
    assert_eq!(
        meters
            .iter()
            .map(|m| m["used_percent"].as_f64().unwrap())
            .collect::<Vec<_>>(),
        [30.0, 100.0, 50.0]
    );
    let grant = rows("grant");
    assert_eq!(grant.len(), 1);
    assert_eq!(grant[0]["remaining"], "2");
}
