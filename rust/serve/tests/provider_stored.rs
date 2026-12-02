use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use oxap_auth::{AuthStore, ProviderAuth};
use oxap_inference_serve::{PROFILE, PROTOCOL, VERSION};
use oxap_provider_catalog::EnvironmentValue;
use oxap_serve::provider::{stored_runner, ProviderStdio};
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
    let output = Shared::default();
    let input = std::io::Cursor::new(input.join("\n").into_bytes());
    let runner = Arc::new(stored_runner(environment, store));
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
