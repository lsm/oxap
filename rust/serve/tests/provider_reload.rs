use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use oxap_auth::{AuthStore, ProviderAuth};
use oxap_inference_serve::{Granted, PROFILE, PROTOCOL, VERSION};
use oxap_provider_catalog::EnvironmentValue;
use oxap_serve::provider::{stored_served, ProviderStdio, Served};
use serde_json::{json, Value};

const LISTING: &str = r#"{"object":"list","data":[{"id":"deepseek-v4-pro","object":"model"}]}"#;
const WAIT: Duration = Duration::from_secs(10);

fn line(kind: &str, id: &str, payload: Value) -> String {
    json!({"protocol": PROTOCOL, "version": VERSION, "profile": PROFILE, "type": kind, "id": id, "payload": payload})
        .to_string()
}

fn create(id: &str) -> String {
    line(
        "inference.create.request",
        id,
        json!({"model_ref": "deepseek/openai-chat-completions@deepseek-v4-pro",
            "messages": [{"role": "user", "content": "hi"}]}),
    )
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

struct Lines {
    next: mpsc::Receiver<String>,
    held: Vec<u8>,
}

impl Read for Lines {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.held.is_empty() {
            match self.next.recv() {
                Ok(line) => self.held = format!("{line}\n").into_bytes(),
                Err(_) => return Ok(0),
            }
        }
        let count = buf.len().min(self.held.len());
        buf[..count].copy_from_slice(&self.held[..count]);
        self.held.drain(..count);
        Ok(count)
    }
}

struct Hub {
    send: mpsc::Sender<String>,
    output: Shared,
}

impl Hub {
    fn start(served: Arc<Served>) -> Hub {
        let (send, next) = mpsc::channel();
        let output = Shared::default();
        let written = output.clone();
        let input = BufReader::new(Lines {
            next,
            held: Vec::new(),
        });
        std::thread::spawn(move || {
            ProviderStdio::default().serve_reloading(served, input, written)
        });
        Hub { send, output }
    }

    fn ask(&self, line: String, id: &str) -> Value {
        self.send.send(line).unwrap();
        let deadline = Instant::now() + WAIT;
        while Instant::now() < deadline {
            let held = String::from_utf8(self.output.0.lock().unwrap().clone()).unwrap();
            let answer = held
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .find(|answer| answer["in_reply_to"] == id);
            if let Some(answer) = answer {
                return answer;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("no answer to {id}");
    }

    fn described(&self, id: &str) -> Vec<String> {
        let answer = self.ask(line("provider.describe.request", id, json!({})), id);
        answer["payload"]["providers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|provider| provider["id"].as_str().unwrap().to_owned())
            .collect()
    }
}

fn listing_provider(answers: mpsc::Receiver<bool>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut header = String::new();
            while reader.read_line(&mut header).is_ok_and(|read| read > 2) {
                header.clear();
            }
            let (status, body) = match answers.recv() {
                Ok(true) => ("200 OK", LISTING),
                _ => ("500 Internal Server Error", "{}"),
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    base
}

fn stored_deepseek(answers: mpsc::Receiver<bool>) -> Arc<Served> {
    let environment = vec![EnvironmentValue::new(
        "DEEPSEEK_BASE_URL",
        listing_provider(answers),
    )];
    stored_served(environment, || {
        let mut store = AuthStore::default();
        store.providers.insert(
            "deepseek".into(),
            ProviderAuth::ApiKey {
                key: "sk-stored".into(),
                region: None,
            },
        );
        store
    })
}

#[test]
fn the_hub_answers_while_discovery_runs_and_serves_a_provider_once_its_models_load() {
    let (answer, answers) = mpsc::channel();
    let served = stored_deepseek(answers);
    let hub = Hub::start(served.clone());
    let refused = hub.ask(create("c1"), "c1");
    assert_eq!(refused["payload"]["error"]["code"], "provider_unavailable");
    assert!(!hub.described("d1").contains(&"deepseek".to_owned()));
    answer.send(true).unwrap();
    assert!(served.wait(0, WAIT) >= 1);
    assert!(hub.described("d2").contains(&"deepseek".to_owned()));
}

#[test]
fn a_refusal_for_a_provider_whose_models_did_not_load_reloads_them() {
    let (answer, answers) = mpsc::channel();
    let served = stored_deepseek(answers);
    answer.send(false).unwrap();
    assert_eq!(served.wait(0, WAIT), 1);
    let hub = Hub::start(served.clone());
    assert!(!hub.described("d1").contains(&"deepseek".to_owned()));
    answer.send(true).unwrap();
    let refused = hub.ask(create("c1"), "c1");
    assert_eq!(refused["payload"]["error"]["code"], "provider_unavailable");
    assert_eq!(served.wait(1, WAIT), 2);
    assert!(hub.described("d2").contains(&"deepseek".to_owned()));
}

#[test]
fn a_grant_bound_before_a_reload_still_resolves_after_it() {
    let (answer, answers) = mpsc::channel();
    let served = stored_deepseek(answers);
    answer.send(false).unwrap();
    assert_eq!(served.wait(0, WAIT), 1);
    let reference = served
        .runner()
        .grants
        .bind("deepseek", "sk-granted".into(), i64::MAX);
    let hub = Hub::start(served.clone());
    answer.send(true).unwrap();
    hub.ask(create("c1"), "c1");
    assert_eq!(served.wait(1, WAIT), 2);
    assert_eq!(
        served.runner().grants.lookup(&reference, "deepseek", 0),
        Granted::Live("sk-granted".into())
    );
}

#[test]
fn a_reload_keeps_the_usage_snapshot_and_the_rate_limits() {
    let (answer, answers) = mpsc::channel();
    let served = stored_deepseek(answers);
    let before = served.runner();
    answer.send(true).unwrap();
    assert!(served.wait(0, WAIT) >= 1);
    let after = served.runner();
    assert!(!Arc::ptr_eq(&before, &after));
    assert!(Arc::ptr_eq(&before.usage, &after.usage));
    assert!(Arc::ptr_eq(&before.rates, &after.rates));
}

#[test]
fn closing_the_connection_releases_its_grants() {
    let (answer, answers) = mpsc::channel();
    let served = stored_deepseek(answers);
    answer.send(false).unwrap();
    assert_eq!(served.wait(0, WAIT), 1);
    let reference = served
        .runner()
        .grants
        .bind("deepseek", "sk-granted".into(), i64::MAX);
    ProviderStdio::default()
        .serve_reloading(served.clone(), std::io::empty(), Vec::new())
        .unwrap();
    assert_eq!(
        served.runner().grants.lookup(&reference, "deepseek", 0),
        Granted::Unknown
    );
}
