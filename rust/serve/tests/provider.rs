use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
#[cfg(oxap_grant_channel)]
use std::sync::atomic::AtomicI64;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use oxap_inference_serve::{Runner, PROFILE, PROTOCOL, VERSION};
use oxap_provider::{ListedModel, Model};
use oxap_provider_catalog::{Catalog, Endpoint, EnvironmentValue, Provider};
use oxap_serve::endpoint::{EndpointError, DEFAULT_FRAME_LIMIT};
use oxap_serve::provider::ProviderStdio;
use serde_json::{json, Value};

const MODEL_REF: &str = "deepseek/openai-chat-completions@deepseek-v4-pro";

fn line(kind: &str, id: &str, payload: Value) -> String {
    json!({"protocol": PROTOCOL, "version": VERSION, "profile": PROFILE, "type": kind, "id": id, "payload": payload})
        .to_string()
}

fn create(id: &str, model_ref: &str) -> String {
    line(
        "inference.create.request",
        id,
        json!({"model_ref": model_ref, "messages": [{"role": "user", "content": "hi"}]}),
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

impl Shared {
    fn lines(&self) -> Vec<Value> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

fn run_with(
    served: ProviderStdio,
    runner: Runner,
    input: &[u8],
) -> (Result<(), EndpointError>, Vec<Value>) {
    let output = Shared::default();
    let input = std::io::Cursor::new(input.to_vec());
    let result = served.serve(Arc::new(runner), input, output.clone());
    (result, output.lines())
}

fn run(runner: Runner, input: &[u8]) -> (Result<(), EndpointError>, Vec<Value>) {
    run_with(ProviderStdio::default(), runner, input)
}

fn answer(envelope: &Value) -> (&str, &str, &str, &str) {
    (
        envelope["type"].as_str().unwrap(),
        envelope["in_reply_to"].as_str().unwrap(),
        envelope["payload"]["error"]["code"].as_str().unwrap(),
        envelope["profile"].as_str().unwrap(),
    )
}

#[test]
fn each_addressable_request_line_is_answered_once_in_order_and_blank_lines_are_skipped() {
    let mut wrong_profile: Value = serde_json::from_str(&create("p1", MODEL_REF)).unwrap();
    wrong_profile["profile"] = json!("agent-control-core");
    let mut old_version: Value = serde_json::from_str(&create("v1", MODEL_REF)).unwrap();
    old_version["version"] = json!("0.0");
    let mut retired: Value = serde_json::from_str(&create("r1", MODEL_REF)).unwrap();
    retired["protocol"] = json!("open-agent-protocol");
    retired["version"] = json!("0.1");
    let mut untyped: Value = serde_json::from_str(&create("t1", MODEL_REF)).unwrap();
    untyped["type"] = json!(3);
    let input = [
        String::new(),
        wrong_profile.to_string(),
        old_version.to_string(),
        retired.to_string(),
        untyped.to_string(),
        line("inference.cancel.request", "x1", json!({})),
        line("inference.create.request", "b1", json!({"messages": 3})),
        line(
            "inference.create.request",
            "u1",
            json!({"model_ref": MODEL_REF, "messages": [{"role": "user", "content": "hi"}], "unknown": 1}),
        ),
        line("inference.create.request", "m1", json!({"model_ref": MODEL_REF})),
        create("d1", MODEL_REF).replacen("\"model_ref\":", "\"model_ref\":\"x\",\"model_ref\":", 1),
        create("c1", "no-slash"),
    ]
    .join("\n");
    let (served, answers) = run(Runner::default(), input.as_bytes());
    assert!(served.is_ok());
    let seen: Vec<_> = answers.iter().map(answer).collect();
    assert_eq!(
        seen,
        vec![
            ("error", "p1", "protocol_violation", PROFILE),
            ("error", "v1", "unsupported_version", PROFILE),
            ("error", "r1", "unsupported_version", PROFILE),
            ("error", "t1", "invalid_request", PROFILE),
            ("error", "x1", "invalid_request", PROFILE),
            ("error", "b1", "invalid_request", PROFILE),
            ("error", "u1", "invalid_request", PROFILE),
            ("error", "m1", "invalid_request", PROFILE),
            ("error", "d1", "invalid_request", PROFILE),
            (
                "inference.create.response",
                "c1",
                "invalid_request",
                PROFILE
            ),
        ]
    );
    assert_eq!(answers[0]["payload"]["protocol_versions"], json!([VERSION]));
    assert_eq!(answers.last().unwrap()["payload"]["accepted"], json!(false));
    let ids: std::collections::BTreeSet<_> = answers
        .iter()
        .map(|envelope| envelope["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), answers.len());
}

#[test]
fn a_line_whose_framing_or_addressee_is_in_doubt_ends_the_stream_unanswered() {
    let fatal = [
        "not json".to_owned(),
        "[1]".to_owned(),
        json!({"type": "inference.create.request", "id": "n1"}).to_string(),
        create("", MODEL_REF),
        String::from_utf8(vec![b'a'; DEFAULT_FRAME_LIMIT + 1]).unwrap(),
    ];
    for bad in fatal {
        let input = format!("{bad}\n{}\n", create("after", "no-slash"));
        let (served, answers) = run(Runner::default(), input.as_bytes());
        assert!(
            matches!(
                served,
                Err(EndpointError::MalformedLine(_) | EndpointError::FrameTooLarge(_))
            ),
            "{served:?}"
        );
        assert!(answers.is_empty(), "{answers:?}");
    }
}

fn chunk(delta: &str, finish: &str) -> String {
    format!(
        "data: {{\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"created\":1,\"model\":\"deepseek-v4-pro\",\"choices\":[{{\"index\":0,\"delta\":{delta},\"finish_reason\":{finish}}}]}}\n\n"
    )
}

fn read_request_head(stream: &mut TcpStream) -> Option<String> {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    while !String::from_utf8_lossy(&data).contains("\r\n\r\n") {
        let read = stream.read(&mut buffer).unwrap_or(0);
        if read == 0 {
            return None;
        }
        data.extend_from_slice(&buffer[..read]);
    }
    let text = String::from_utf8_lossy(&data);
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let length: usize = head
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .map(|value| value.trim().parse().unwrap())
        })
        .unwrap_or(0);
    let mut remaining = length.saturating_sub(body.len());
    while remaining > 0 {
        let read = stream.read(&mut buffer).unwrap_or(0);
        if read == 0 {
            return None;
        }
        remaining = remaining.saturating_sub(read);
    }
    Some(head.to_owned())
}

fn provider_answering_once_both_arrive() -> (String, std::thread::JoinHandle<bool>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let held = std::thread::spawn(move || {
        let mut streams = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while streams.len() < 2 && Instant::now() < deadline {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    streams.push(stream);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        let both = streams.len() == 2;
        for mut stream in streams {
            let _ = read_request_head(&mut stream);
            let body = chunk(r#"{"role":"assistant","content":"hi"}"#, "null")
                + &chunk("{}", "\"stop\"")
                + "data: [DONE]\n\n";
            let head =
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body.as_bytes());
        }
        both
    });
    (base, held)
}

fn runner_at(base: String) -> Runner {
    let issued = Arc::new(AtomicUsize::new(0));
    Runner {
        catalog: Catalog {
            providers: vec![Provider {
                id: "deepseek".into(),
                auth: vec!["api_key".into()],
                credential_env: vec!["DEEPSEEK_API_KEY".into()],
                wires: vec!["openai-completions".into()],
                endpoints: vec![Endpoint {
                    wire: "openai-completions".into(),
                    base_url: base.clone(),
                    ..Endpoint::default()
                }],
                ..Provider::default()
            }],
        },
        environment: vec![EnvironmentValue::new("DEEPSEEK_API_KEY", "sk-oxap-test")],
        models: vec![ListedModel {
            model: Model {
                id: "deepseek-v4-pro".into(),
                api: "openai-completions".into(),
                provider: "deepseek".into(),
                base_url: Some(base),
                ..Model::default()
            },
            name: "deepseek-v4-pro".into(),
            context_window: 0,
            image_input: false,
            discovered: false,
            published: Default::default(),
        }],
        new_id: Some(Box::new(move || {
            format!("i{}", issued.fetch_add(1, Ordering::SeqCst) + 1)
        })),
        ..Runner::default()
    }
}

#[test]
fn a_second_create_is_dispatched_while_the_first_still_streams() {
    let (base, held) = provider_answering_once_both_arrive();
    let runner = runner_at(base);
    let input = format!("{}\n{}\n", create("c1", MODEL_REF), create("c2", MODEL_REF));
    let (served, answers) = run(runner, input.as_bytes());
    assert!(served.is_ok());
    assert!(
        held.join().unwrap(),
        "the provider never held two requests at once"
    );
    let mut settled: Vec<_> = answers
        .iter()
        .filter(|envelope| envelope["type"] == "inference.completed")
        .map(|envelope| envelope["inference_id"].as_str().unwrap().to_owned())
        .collect();
    settled.sort();
    assert_eq!(settled, vec!["i1", "i2"]);
}

#[test]
fn control_frames_are_answered_and_the_stream_carries_on() {
    let input = [
        json!({"control": "specimen", "id": "s1"}).to_string(),
        json!({"control": "replay", "id": "r1"}).to_string(),
        create("c1", "no-slash"),
    ]
    .join("\n");
    let (served, answers) = run(Runner::default(), input.as_bytes());
    assert!(served.is_ok());
    let seen: Vec<_> = answers
        .iter()
        .map(|answer| {
            (
                answer["control"].as_str().unwrap_or_default(),
                answer["id"].as_str().unwrap_or_default(),
                answer["code"].as_str().unwrap_or_default(),
                answer["in_reply_to"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            ("specimen.error", "s1", "unsupported", ""),
            ("replay.error", "r1", "unsupported_control", ""),
            ("", "e1", "", "c1"),
        ]
    );
}

struct Held(mpsc::Receiver<()>);

impl Read for Held {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        let _ = self.0.recv();
        Ok(0)
    }
}

#[test]
fn a_stop_ends_serving_while_stdin_is_still_open() {
    let (_open, held) = mpsc::channel();
    let served = ProviderStdio::default();
    served.stopper()();
    let output = Shared::default();
    let result = served.serve(
        Arc::new(Runner::default()),
        std::io::BufReader::new(Held(held)),
        output.clone(),
    );
    assert!(result.is_ok(), "{result:?}");
    assert!(output.lines().is_empty());
}

#[test]
fn an_inference_that_never_settles_fails_the_close_after_the_window() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let held: Vec<_> = listener.incoming().collect();
        drop(held);
    });
    let mut served = ProviderStdio::default();
    served.settle = Duration::from_millis(200);
    let input = format!("{}\n", create("c1", MODEL_REF));
    let (result, answers) = run_with(served, runner_at(base), input.as_bytes());
    assert!(
        matches!(result, Err(EndpointError::ShutdownStalled)),
        "{result:?}"
    );
    assert_eq!(answers[0]["payload"]["accepted"], json!(true));
}

struct Stuck(mpsc::Receiver<()>);

impl Write for Stuck {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        let _ = self.0.recv();
        Ok(0)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_host_that_stops_reading_stdout_fails_the_close_after_the_window() {
    let (_open, stuck) = mpsc::channel();
    let mut served = ProviderStdio::default();
    served.settle = Duration::from_millis(200);
    let input = format!("{}\n", create("c1", "no-slash"));
    let result = served.serve(
        Arc::new(Runner::default()),
        std::io::Cursor::new(input.into_bytes()),
        Stuck(stuck),
    );
    assert!(
        matches!(result, Err(EndpointError::ShutdownStalled)),
        "{result:?}"
    );
}

fn provider_streaming(deltas: usize) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = read_request_head(&mut stream);
        let mut body = chunk(r#"{"role":"assistant","content":"a"}"#, "null");
        for _ in 0..deltas {
            body += &chunk(r#"{"content":"a"}"#, "null");
        }
        body += &chunk("{}", "\"stop\"");
        body += "data: [DONE]\n\n";
        let head =
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(body.as_bytes());
    });
    base
}

#[test]
fn an_output_stall_in_a_stream_ends_serving_while_stdin_is_still_open() {
    let base = provider_streaming(200);
    let (_open_input, held) = mpsc::channel();
    let (_open_output, stuck) = mpsc::channel();
    let mut served = ProviderStdio::default();
    served.write_stall = Duration::from_millis(100);
    let input = std::io::Cursor::new(format!("{}\n", create("c1", MODEL_REF)).into_bytes())
        .chain(Held(held));
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let result = served.serve(
            Arc::new(runner_at(base)),
            std::io::BufReader::new(input),
            Stuck(stuck),
        );
        let _ = done.send(result);
    });
    let result = finished.recv_timeout(Duration::from_secs(10));
    assert!(
        matches!(result, Ok(Err(EndpointError::ShutdownStalled))),
        "{result:?}"
    );
}

struct Lines {
    next: mpsc::Receiver<String>,
    pending: Vec<u8>,
}

impl Read for Lines {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.pending.is_empty() {
            match self.next.recv() {
                Ok(line) => self.pending = format!("{line}\n").into_bytes(),
                Err(_) => return Ok(0),
            }
        }
        let count = buffer.len().min(self.pending.len());
        buffer[..count].copy_from_slice(&self.pending[..count]);
        self.pending.drain(..count);
        Ok(count)
    }
}

fn scoped(kind: &str, id: &str, inference_id: &str) -> String {
    json!({"protocol": PROTOCOL, "version": VERSION, "profile": PROFILE, "type": kind, "id": id, "inference_id": inference_id, "payload": {}})
        .to_string()
}

fn provider_silent_after_first_chunk() -> (String, mpsc::Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (hung_up, closed) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let _ = read_request_head(&mut stream);
        let head =
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
        let _ = stream.write_all(head.as_bytes());
        let first = chunk(r#"{"role":"assistant","content":"hel"}"#, "null");
        let _ = stream.write_all(first.as_bytes());
        while matches!(stream.read(&mut [0; 64]), Ok(read) if read > 0) {}
        let _ = hung_up.send(());
    });
    (base, closed)
}

fn first_matching(output: &Shared, wanted: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(envelope) = output.lines().into_iter().find(&wanted) {
            return envelope;
        }
        assert!(Instant::now() < deadline, "{:?}", output.lines());
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn answered(output: &Shared, request: &str) -> Value {
    first_matching(output, |envelope| envelope["in_reply_to"] == request)
}

fn seen(output: &Shared, kind: &str) -> Value {
    first_matching(output, |envelope| envelope["type"] == kind)
}

#[test]
fn a_live_sync_returns_partial_text_and_a_cancel_closes_a_silent_provider() {
    let (base, closed) = provider_silent_after_first_chunk();
    let (send, next) = mpsc::channel();
    let output = Shared::default();
    let sink = output.clone();
    let served = std::thread::spawn(move || {
        let input = std::io::BufReader::new(Lines {
            next,
            pending: Vec::new(),
        });
        let mut endpoint = ProviderStdio::default();
        endpoint.specimens = true;
        endpoint.serve(Arc::new(runner_at(base)), input, sink)
    });
    send.send(create("c1", MODEL_REF)).unwrap();
    seen(&output, "inference.part.delta");

    send.send(json!({"control": "specimen", "id": "live"}).to_string())
        .unwrap();
    let specimen = first_matching(&output, |frame| frame.get("control").is_some());
    assert_eq!(
        specimen,
        json!({"control": "specimen.error", "id": "live",
        "code": "inference_active", "message": "specimens are answered only on a connection with no active inference"})
    );

    send.send(scoped("inference.sync.request", "s1", "i1"))
        .unwrap();
    let synced = answered(&output, "s1");
    let snapshot = json!([{"role": "assistant", "content": [{"type": "text", "text": "hel"}]}]);
    assert_eq!(
        (&synced["type"], &synced["inference_id"], &synced["payload"]),
        (
            &json!("inference.sync.response"),
            &json!("i1"),
            &json!({ "snapshot": snapshot })
        )
    );

    send.send(scoped("inference.cancel.request", "x1", "i1"))
        .unwrap();
    let cancelled = answered(&output, "x1");
    assert_eq!(
        (
            &cancelled["type"],
            &cancelled["inference_id"],
            &cancelled["payload"]
        ),
        (
            &json!("inference.cancel.response"),
            &json!("i1"),
            &json!({"accepted": true})
        )
    );
    let failed = seen(&output, "inference.failed");
    assert!(
        closed.recv_timeout(Duration::from_secs(5)).is_ok(),
        "the hub kept the cancelled provider connection open"
    );
    assert_eq!(failed["payload"]["error"]["code"], json!("aborted"));

    send.send(scoped("inference.sync.request", "s2", "i1"))
        .unwrap();
    send.send(scoped("inference.cancel.request", "x2", "i1"))
        .unwrap();
    send.send(line("inference.cancel.request", "x3", json!({})))
        .unwrap();
    let late_sync = answered(&output, "s2");
    let late_cancel = answered(&output, "x2");
    let unscoped = answered(&output, "x3");
    drop(send);
    assert!(served.join().unwrap().is_ok());
    assert_eq!(
        (&late_sync["type"], &late_sync["payload"]),
        (&json!("inference.sync.response"), &json!({}))
    );
    assert_eq!(late_cancel["payload"], json!({"accepted": false}));
    assert_eq!(
        (&unscoped["type"], &unscoped["payload"]["error"]["code"]),
        (&json!("error"), &json!("invalid_request"))
    );
}

fn listed(provider: &str, api: &str, id: &str, base: &str) -> ListedModel {
    ListedModel {
        model: Model {
            id: id.into(),
            api: api.into(),
            provider: provider.into(),
            base_url: Some(base.into()),
            ..Model::default()
        },
        name: id.into(),
        context_window: 0,
        image_input: false,
        discovered: true,
        published: Default::default(),
    }
}

fn catalog_runner() -> Runner {
    let mut pro = listed(
        "deepseek",
        "openai-completions",
        "deepseek-v4-pro",
        "http://deepseek.test",
    );
    pro.model.reasoning = true;
    pro.model.context_window = 128_000;
    pro.model.max_tokens = 8_192;
    let mut flash = listed(
        "deepseek",
        "openai-completions",
        "deepseek-v4-flash",
        "http://deepseek.test",
    );
    flash.name = String::new();
    flash.model.context_window = 64_000;
    flash.model.max_tokens = 16_384;
    flash.image_input = true;
    Runner {
        models: vec![
            pro,
            listed(
                "deepseek",
                "no-such-wire",
                "unserved",
                "http://deepseek.test",
            ),
            flash,
            listed(
                "anthropic",
                "anthropic-messages",
                "claude-test",
                "http://anthropic.test",
            ),
        ],
        ..Runner::default()
    }
}

fn served_by(id: &str, endpoint: &str, wire: &str) -> Value {
    let (credential_grant, grant_kinds) = if oxap_serve::grant::SUPPORTED {
        ("out_of_band", vec!["static"])
    } else {
        ("none", vec![])
    };
    json!({"id": id, "wire": wire, "framing": "sse", "endpoint": endpoint,
        "snapshot_policies": ["never"], "answers_sync": true, "credential_grant": credential_grant,
        "grant_kinds": grant_kinds, "allows_anonymous": false, "round_trips_carry": false})
}

#[test]
fn describe_and_models_list_publish_the_served_providers_and_their_models() {
    let input = [
        line("provider.describe.request", "d1", json!({})),
        line("provider.models.list.request", "m1", json!({})),
        line(
            "provider.models.list.request",
            "m2",
            json!({"provider_id": "anthropic"}),
        ),
        line(
            "provider.models.list.request",
            "m3",
            json!({"provider_id": "nope"}),
        ),
    ]
    .join("\n");
    let (served, answers) = run(catalog_runner(), input.as_bytes());
    assert!(served.is_ok());
    let kinds: Vec<_> = answers
        .iter()
        .map(|answer| {
            (
                answer["type"].as_str().unwrap(),
                answer["in_reply_to"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("provider.describe.response", "d1"),
            ("provider.models.list.response", "m1"),
            ("provider.models.list.response", "m2"),
            ("error", "m3"),
        ]
    );
    let mut deepseek = served_by(
        "deepseek",
        "http://deepseek.test",
        "openai-chat-completions",
    );
    deepseek["context_window"] = json!(128_000);
    deepseek["max_output_tokens"] = json!(16_384);
    let anthropic = served_by("anthropic", "http://anthropic.test", "anthropic-messages");
    assert_eq!(
        answers[0]["payload"],
        json!({
            "providers": [deepseek, anthropic],
            "protocol_versions": [VERSION],
            "profile_revision": "ea5e5b9b29dc27a3e84eb6fe6a0f5055fb437988",
        })
    );
    let claude = json!({"model_ref": "anthropic/anthropic-messages@claude-test",
        "model_id": "claude-test", "display_name": "claude-test", "provider_id": "anthropic",
        "wire": "anthropic-messages", "capabilities": ["chat", "streaming", "tools"],
        "auth_status": "unknown", "input_modalities": ["text"], "output_modalities": ["text"]});
    let pro = json!({"model_ref": "deepseek/openai-chat-completions@deepseek-v4-pro",
        "model_id": "deepseek-v4-pro", "display_name": "deepseek-v4-pro", "provider_id": "deepseek",
        "wire": "openai-chat-completions", "context_window": 128_000, "max_output_tokens": 8_192,
        "capabilities": ["chat", "streaming", "tools", "reasoning"], "auth_status": "unknown",
        "input_modalities": ["text"], "output_modalities": ["text"]});
    let flash = json!({"model_ref": "deepseek/openai-chat-completions@deepseek-v4-flash",
        "model_id": "deepseek-v4-flash", "provider_id": "deepseek",
        "wire": "openai-chat-completions", "context_window": 64_000, "max_output_tokens": 16_384,
        "capabilities": ["chat", "streaming", "tools", "vision"], "auth_status": "unknown",
        "input_modalities": ["text", "image"], "output_modalities": ["text"]});
    assert_eq!(
        answers[1]["payload"],
        json!({"models": [pro, flash, claude.clone()], "catalog": {"complete": false}})
    );
    assert_eq!(
        answers[2]["payload"],
        json!({"models": [claude], "catalog": {"complete": false}})
    );
    assert_eq!(
        answers[3]["payload"]["error"],
        json!({"code": "model_not_found", "message": "no such provider"})
    );
    let revision = answers[0]["capability_revision"].as_str().unwrap();
    assert!(!revision.is_empty());
    assert_eq!(answers[1]["capability_revision"], json!(revision));
    assert_eq!(answers[2]["capability_revision"], json!(revision));
    let mut fewer = catalog_runner();
    fewer.models.pop();
    let asked = line("provider.describe.request", "d2", json!({}));
    let (_, answers) = run(fewer, asked.as_bytes());
    assert_ne!(answers[0]["capability_revision"], json!(revision));
}

#[test]
fn a_google_model_is_published_on_the_other_wire_with_its_wire_id() {
    let runner = Runner {
        models: vec![
            listed(
                "google",
                "google-generative-ai",
                "gemini-2.5-pro",
                "http://google.test",
            ),
            listed(
                "google",
                "google-gemini-cli",
                "gemini-2.5-pro",
                "http://google.test",
            ),
        ],
        ..Runner::default()
    };
    let input = [
        line("provider.describe.request", "d1", json!({})),
        line("provider.models.list.request", "m1", json!({})),
    ]
    .join("\n");
    let (_, answers) = run(runner, input.as_bytes());
    let providers = &answers[0]["payload"]["providers"];
    for (index, wire_id) in ["google-generative-ai", "google-gemini-cli"]
        .iter()
        .enumerate()
    {
        assert_eq!(providers[index]["id"], "google", "{providers}");
        assert_eq!(providers[index]["wire"], "other", "{providers}");
        assert_eq!(providers[index]["wire_id"], *wire_id, "{providers}");
        let models = &answers[1]["payload"]["models"];
        assert_eq!(
            models[index]["model_ref"],
            format!("google/other:{wire_id}@gemini-2.5-pro"),
            "{models}"
        );
        assert_eq!(models[index]["wire"], "other", "{models}");
    }
}

#[test]
fn an_ollama_model_is_published_on_the_other_wire_with_ndjson_framing() {
    let runner = Runner {
        models: vec![listed("ollama", "ollama", "llama3", "http://ollama.test")],
        ..Runner::default()
    };
    let input = [
        line("provider.describe.request", "d1", json!({})),
        line("provider.models.list.request", "m1", json!({})),
    ]
    .join("\n");
    let (_, answers) = run(runner, input.as_bytes());
    let providers = &answers[0]["payload"]["providers"];
    assert_eq!(providers[0]["wire"], "other", "{providers}");
    assert_eq!(providers[0]["wire_id"], "ollama-chat", "{providers}");
    assert_eq!(providers[0]["framing"], "ndjson", "{providers}");
    let models = &answers[1]["payload"]["models"];
    assert_eq!(
        models[0]["model_ref"], "ollama/other:ollama-chat@llama3",
        "{models}"
    );
}

#[test]
fn a_responses_model_is_published_on_the_responses_wire() {
    let runner = Runner {
        models: vec![listed(
            "openai",
            "openai-responses",
            "gpt-5",
            "http://openai.test",
        )],
        ..Runner::default()
    };
    let input = [
        line("provider.describe.request", "d1", json!({})),
        line("provider.models.list.request", "m1", json!({})),
    ]
    .join("\n");
    let (_, answers) = run(runner, input.as_bytes());
    let providers = &answers[0]["payload"]["providers"];
    assert_eq!(providers[0]["id"], "openai", "{providers}");
    assert_eq!(providers[0]["wire"], "openai-responses", "{providers}");
    let models = &answers[1]["payload"]["models"];
    assert_eq!(
        models[0]["model_ref"], "openai/openai-responses@gpt-5",
        "{models}"
    );
}

const SPECIMENS: [&str; 12] = [
    "provider.describe.response",
    "provider.models.list.response",
    "inference.create.response",
    "inference.started",
    "inference.part.started",
    "inference.part.delta",
    "inference.part.ended",
    "inference.completed",
    "inference.failed",
    "inference.cancel.response",
    "inference.sync.response",
    "error",
];

#[test]
fn a_specimen_request_draws_one_frame_of_each_announced_type_and_allocates_nothing() {
    let input = [
        json!({"control": "specimen", "id": "s1"}).to_string(),
        scoped("inference.sync.request", "y1", "specimen-inference"),
    ]
    .join("\n");
    let mut served = ProviderStdio::default();
    served.specimens = true;
    let (result, answers) = run_with(served, catalog_runner(), input.as_bytes());
    assert!(result.is_ok());
    let excluded = if oxap_serve::grant::SUPPORTED {
        vec![
            "provider.credential.grant.channel",
            "provider.credential.grant.response",
        ]
    } else {
        vec![]
    };
    assert_eq!(
        answers[0],
        json!({"control": "specimen.accepted", "id": "s1", "types": SPECIMENS,
            "excluded": excluded})
    );
    assert_eq!(answers.len(), SPECIMENS.len() + 2);
    let specimens = &answers[1..=SPECIMENS.len()];
    let kinds: Vec<_> = specimens.iter().map(|envelope| &envelope["type"]).collect();
    let announced: Vec<_> = SPECIMENS.iter().map(|kind| json!(kind)).collect();
    assert_eq!(kinds, announced.iter().collect::<Vec<_>>());
    let trace: Vec<_> = specimens.iter().map(Value::to_string).collect();
    let checked = oxap_validation::ProviderValidator::new()
        .unwrap()
        .validate(trace.join("\n").as_bytes(), "");
    let found: Vec<_> = checked
        .diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.envelope_type.as_str()))
        .collect();
    assert_eq!(found, vec![("event_after_terminal", "inference.failed")]);
    let sequences: Vec<_> = specimens
        .iter()
        .filter_map(|envelope| envelope["sequence"].as_u64())
        .collect();
    assert_eq!(sequences, vec![1, 2, 3, 4, 5, 6]);
    let late = &answers[SPECIMENS.len() + 1];
    assert_eq!(
        (&late["in_reply_to"], &late["payload"]),
        (&json!("y1"), &json!({}))
    );
}

#[test]
fn a_hub_not_started_for_specimens_refuses_the_request() {
    let input = json!({"control": "specimen", "id": "s1"}).to_string();
    let (result, answers) = run(catalog_runner(), input.as_bytes());
    assert!(result.is_ok());
    assert_eq!(
        answers,
        vec![
            json!({"control": "specimen.error", "id": "s1", "code": "unsupported", "message": "this endpoint was not started with --specimens"})
        ]
    );
}

fn grant(id: &str, provider: &str, nonce: &str, extra: Value) -> String {
    let mut payload = json!({"provider_id": provider, "nonce": nonce});
    payload
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    line("provider.credential.grant.request", id, payload)
}

#[cfg(oxap_grant_channel)]
fn create_with(id: &str, credential_ref: &str) -> String {
    let payload = json!({"model_ref": MODEL_REF, "credential_ref": credential_ref,
        "messages": [{"role": "user", "content": "hi"}]});
    line("inference.create.request", id, payload)
}

#[cfg(oxap_grant_channel)]
struct Serving {
    send: mpsc::Sender<String>,
    output: Shared,
    served: std::thread::JoinHandle<Result<(), EndpointError>>,
}

#[cfg(oxap_grant_channel)]
fn serving(runner: Runner) -> Serving {
    let (send, next) = mpsc::channel();
    let output = Shared::default();
    let sink = output.clone();
    let served = std::thread::spawn(move || {
        let input = std::io::BufReader::new(Lines {
            next,
            pending: Vec::new(),
        });
        ProviderStdio::default().serve(Arc::new(runner), input, sink)
    });
    Serving {
        send,
        output,
        served,
    }
}

#[cfg(oxap_grant_channel)]
impl Serving {
    fn ask(&self, line: String) {
        self.send.send(line).unwrap();
    }

    fn answer(&self, request: &str, kind: &str) -> Value {
        first_matching(&self.output, |envelope| {
            envelope["in_reply_to"] == request && envelope["type"] == kind
        })
    }

    fn close(self) {
        drop(self.send);
        assert!(self.served.join().unwrap().is_ok());
    }
}

#[cfg(oxap_grant_channel)]
fn deliver(channel: &Value, bytes: &[u8]) -> std::path::PathBuf {
    let path = std::path::PathBuf::from(channel["payload"]["channel"].as_str().unwrap());
    let mut stream = std::os::unix::net::UnixStream::connect(&path).unwrap();
    stream.write_all(bytes).unwrap();
    path
}

#[cfg(oxap_grant_channel)]
fn provider_recording_authorization() -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (seen, authorization) = mpsc::channel();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let Some(head) = read_request_head(&mut stream) else {
            return;
        };
        let sent = head.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("authorization")
                .then(|| value.trim().to_owned())
        });
        let _ = seen.send(sent.unwrap_or_default());
        let body = chunk(r#"{"role":"assistant","content":"hi"}"#, "null")
            + &chunk("{}", "\"stop\"")
            + "data: [DONE]\n\n";
        let head =
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(body.as_bytes());
    });
    (base, authorization)
}

#[cfg(oxap_grant_channel)]
#[test]
fn a_granted_key_reaches_the_provider_in_place_of_the_hosts_own() {
    let (base, authorization) = provider_recording_authorization();
    let hub = serving(runner_at(base));
    hub.ask(grant("g1", "deepseek", "n1", json!({})));
    let channel = hub.answer("g1", "provider.credential.grant.channel");
    assert_eq!(channel["payload"]["nonce"], json!("n1"));
    let socket = deliver(&channel, b"n1\nsk-granted");
    let granted = hub.answer("g1", "provider.credential.grant.response");
    assert_eq!(granted["payload"]["accepted"], json!(true));
    assert!(granted["payload"]["expires_at_ms"].is_i64());
    assert!(!socket.exists());
    let reference = granted["payload"]["credential_ref"].as_str().unwrap();
    hub.ask(create_with("c1", reference));
    let terminal = first_matching(&hub.output, |envelope| {
        matches!(
            envelope["type"].as_str(),
            Some("inference.completed" | "inference.failed")
        )
    });
    assert_eq!(terminal["type"], json!("inference.completed"), "{terminal}");
    assert_eq!(
        authorization.recv_timeout(Duration::from_secs(5)).unwrap(),
        "Bearer sk-granted"
    );
    hub.close();
}

#[cfg(oxap_grant_channel)]
#[test]
fn a_grant_is_refused_for_an_unserved_provider_an_inline_value_a_nonce_in_flight_and_an_empty_channel(
) {
    let hub = serving(runner_at("http://127.0.0.1:9".into()));
    hub.ask(grant("g1", "nosuch", "n1", json!({})));
    hub.ask(grant("g2", "deepseek", "n2", json!({"value": "sk-inline"})));
    hub.ask(grant("g3", "deepseek", "n3", json!({})));
    let channel = hub.answer("g3", "provider.credential.grant.channel");
    hub.ask(grant("g4", "deepseek", "n3", json!({})));
    let refused = |request: &str| {
        let answer = hub.answer(request, "provider.credential.grant.response");
        assert_eq!(answer["payload"]["accepted"], json!(false), "{answer}");
        answer["payload"]["error"]["code"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(refused("g1"), "model_not_found");
    assert_eq!(refused("g2"), "invalid_request");
    assert_eq!(refused("g4"), "invalid_request");
    deliver(&channel, b"n3\n");
    assert_eq!(refused("g3"), "credential_rejected");
    hub.close();
}

#[cfg(oxap_grant_channel)]
#[test]
fn a_granted_reference_past_its_expiry_is_refused_credential_expired() {
    let clock = Arc::new(AtomicI64::new(1_000_000));
    let mut runner = runner_at("http://127.0.0.1:9".into());
    let now = clock.clone();
    runner.now = Some(Arc::new(move || now.load(Ordering::SeqCst)));
    let hub = serving(runner);
    hub.ask(grant("g1", "deepseek", "n1", json!({"ttl_ms": 500})));
    let channel = hub.answer("g1", "provider.credential.grant.channel");
    deliver(&channel, b"n1\nsk-granted");
    let granted = hub.answer("g1", "provider.credential.grant.response");
    assert_eq!(granted["payload"]["expires_at_ms"], json!(1_000_500));
    clock.store(1_000_500, Ordering::SeqCst);
    let reference = granted["payload"]["credential_ref"].as_str().unwrap();
    hub.ask(create_with("c1", reference));
    let refused = hub.answer("c1", "inference.create.response");
    assert_eq!(
        (
            &refused["payload"]["accepted"],
            &refused["payload"]["error"]["code"]
        ),
        (&json!(false), &json!("credential_expired"))
    );
    hub.close();
}

#[cfg(oxap_grant_channel)]
#[test]
fn a_grant_with_invalid_utf8_reports_the_value_error() {
    let hub = serving(runner_at("http://127.0.0.1:9".into()));
    hub.ask(grant("g1", "deepseek", "n1", json!({})));
    let channel = hub.answer("g1", "provider.credential.grant.channel");
    let socket = deliver(&channel, b"n1\n\xff");
    let refused = hub.answer("g1", "provider.credential.grant.response");
    assert_eq!(refused["payload"]["accepted"], json!(false));
    assert_eq!(
        refused["payload"]["error"],
        json!({"code": "credential_rejected", "message": "the credential value must be valid UTF-8"})
    );
    assert!(!socket.exists());
    hub.close();
}

#[cfg(oxap_grant_channel)]
#[test]
fn a_grant_with_an_unrepresentable_expiry_is_refused() {
    let hub = serving(runner_at("http://127.0.0.1:9".into()));
    hub.ask(grant("g1", "deepseek", "n1", json!({"ttl_ms": i64::MAX})));
    let channel = hub.answer("g1", "provider.credential.grant.channel");
    let socket = deliver(&channel, b"n1\nsk-granted");
    let refused = hub.answer("g1", "provider.credential.grant.response");
    assert_eq!(refused["payload"]["accepted"], json!(false));
    assert_eq!(
        refused["payload"]["error"]["code"],
        json!("invalid_request")
    );
    assert!(!socket.exists());
    hub.close();
}

#[cfg(oxap_grant_channel)]
#[test]
fn a_grant_is_accepted_for_a_provider_that_awaits_a_credential_at_a_fixed_endpoint() {
    let mut runner = runner_at("http://127.0.0.1:9".into());
    runner.catalog.providers.push(Provider {
        id: "acme".into(),
        auth: vec!["api_key".into()],
        wires: vec!["anthropic-messages".into()],
        endpoints: vec![Endpoint {
            wire: "anthropic-messages".into(),
            base_url: "https://acme.test".into(),
            ..Endpoint::default()
        }],
        ..Provider::default()
    });
    runner.catalog.providers.push(Provider {
        id: "relay".into(),
        auth: vec!["api_key".into()],
        wires: vec!["anthropic-messages".into()],
        ..Provider::default()
    });
    let hub = serving(runner);
    hub.ask(grant("g1", "relay", "n1", json!({})));
    let refused = hub.answer("g1", "provider.credential.grant.response");
    assert_eq!(
        refused["payload"]["error"]["code"],
        json!("model_not_found")
    );
    hub.ask(grant("g2", "acme", "n2", json!({})));
    let channel = hub.answer("g2", "provider.credential.grant.channel");
    deliver(&channel, b"n2\nsk-granted");
    let granted = hub.answer("g2", "provider.credential.grant.response");
    assert_eq!(granted["payload"]["accepted"], json!(true), "{granted}");
    hub.close();
}

#[cfg(oxap_grant_channel)]
#[test]
fn a_grant_still_awaiting_its_value_is_refused_before_the_hub_returns() {
    let hub = serving(runner_at("http://127.0.0.1:9".into()));
    hub.ask(grant("g1", "deepseek", "n1", json!({})));
    let channel = hub.answer("g1", "provider.credential.grant.channel");
    let output = hub.output.clone();
    hub.close();
    let refused = output.lines().into_iter().find(|envelope| {
        envelope["in_reply_to"] == "g1" && envelope["type"] == "provider.credential.grant.response"
    });
    let refused = refused.expect("the pending grant was answered before serve returned");
    assert_eq!(
        refused["payload"]["error"]["code"],
        json!("credential_rejected")
    );
    let path = channel["payload"]["channel"].as_str().unwrap();
    assert!(!std::path::Path::new(path).exists());
}

#[cfg(oxap_grant_channel)]
#[test]
fn fatal_input_refuses_pending_grants_before_the_hub_returns() {
    for invalid in ["not json".to_owned(), "a".repeat(DEFAULT_FRAME_LIMIT + 1)] {
        let hub = serving(runner_at("http://127.0.0.1:9".into()));
        hub.ask(grant("g1", "deepseek", "n1", json!({})));
        let channel = hub.answer("g1", "provider.credential.grant.channel");
        hub.ask(invalid);
        let output = hub.output.clone();
        assert!(matches!(
            hub.served.join().unwrap(),
            Err(EndpointError::MalformedLine(_) | EndpointError::FrameTooLarge(_))
        ));
        let refused = output
            .lines()
            .into_iter()
            .find(|envelope| {
                envelope["in_reply_to"] == "g1"
                    && envelope["type"] == "provider.credential.grant.response"
            })
            .expect("the pending grant was answered before serve returned");
        assert_eq!(refused["payload"]["accepted"], json!(false));
        assert_eq!(
            refused["payload"]["error"]["code"],
            json!("credential_rejected")
        );
        let path = channel["payload"]["channel"].as_str().unwrap();
        assert!(!std::path::Path::new(path).exists());
    }
}

#[cfg(not(oxap_grant_channel))]
#[test]
fn a_build_without_grant_channels_refuses_the_request() {
    let input = grant("g1", "deepseek", "n1", json!({}));
    let (result, answers) = run(catalog_runner(), input.as_bytes());
    assert!(result.is_ok());
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["in_reply_to"], json!("g1"));
    assert_eq!(
        answers[0]["type"],
        json!("provider.credential.grant.response")
    );
    assert_eq!(answers[0]["payload"]["accepted"], json!(false));
    assert_eq!(
        answers[0]["payload"]["error"]["code"],
        json!("unsupported_feature")
    );
}
