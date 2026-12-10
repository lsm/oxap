use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use oxap_agent::{
    Cancel, Config, Event, ProviderStreamer, Run, RunResult, Termination, ThinkingBudgets,
};
use oxap_inference_serve::Runner;
use oxap_provider::{
    CompatOptions, ContentPart, Message, Model, StopReason, StreamOptions, TextPart, Tool,
    ToolResult, UserContent,
};
use oxap_provider_catalog::{Catalog, Endpoint, EnvironmentValue, Provider};
use serde_json::{json, Value};

const COMPLETIONS: &str = "openai-completions";
const ANTHROPIC: &str = "anthropic-messages";
const KEY: &str = "sk-oxap-test";
const WAIT: Duration = Duration::from_secs(10);

struct Seen {
    head: String,
    body: Value,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

#[derive(Clone)]
enum Reply {
    Send(u16, String),
    Hold(String),
    Silent,
}

fn read_request(stream: &mut TcpStream) -> Seen {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let read = stream.read(&mut buffer).unwrap();
        assert!(read > 0, "the request ended early");
        data.extend_from_slice(&buffer[..read]);
        let text = String::from_utf8_lossy(&data).into_owned();
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let length = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().unwrap())
            })
            .unwrap_or(0);
        if body.len() >= length {
            return Seen {
                head: head.into(),
                body: serde_json::from_str(body).unwrap(),
            };
        }
    }
}

fn serve(replies: Vec<Reply>) -> (String, mpsc::Receiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (sender, seen) = mpsc::channel();
    thread::spawn(move || {
        let mut held = Vec::new();
        for reply in replies {
            let (mut stream, _) = listener.accept().unwrap();
            sender.send(read_request(&mut stream)).unwrap();
            let (status, body) = match &reply {
                Reply::Send(status, body) => (*status, body.as_str()),
                Reply::Hold(body) => (200, body.as_str()),
                Reply::Silent => {
                    held.push(stream);
                    continue;
                }
            };
            let head = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n"
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(body.as_bytes()).unwrap();
            stream.flush().unwrap();
            if matches!(reply, Reply::Hold(_)) {
                held.push(stream);
            }
        }
        thread::sleep(WAIT);
    });
    (base, seen)
}

fn runner(wire: &str, key: Option<&str>) -> Runner {
    Runner {
        catalog: Catalog {
            providers: vec![Provider {
                id: "local".into(),
                auth: vec!["api_key".into()],
                credential_env: vec!["LOCAL_API_KEY".into()],
                wires: vec![wire.into()],
                endpoints: vec![Endpoint {
                    wire: wire.into(),
                    session_header: "x-session".into(),
                    ..Endpoint::default()
                }],
                ..Provider::default()
            }],
        },
        environment: key
            .map(|key| EnvironmentValue::new("LOCAL_API_KEY", key))
            .into_iter()
            .collect(),
        ..Runner::default()
    }
}

fn streamer(wire: &str, key: Option<&str>) -> ProviderStreamer {
    let runner = Arc::new(runner(wire, key));
    ProviderStreamer::new(move || runner.clone())
}

fn config(streamer: ProviderStreamer, wire: &str, base: &str) -> Config {
    Config {
        model: Model {
            id: "local-model".into(),
            api: wire.into(),
            provider: "local".into(),
            base_url: Some(base.into()),
            max_tokens: 8192,
            ..Model::default()
        },
        system_prompt: None,
        streamer: Arc::new(streamer),
        options: StreamOptions::default(),
        tools: Vec::new(),
        compact_tool_output: false,
        max_iterations: 0,
        retry_delay: Duration::from_millis(1),
        max_retry_delay: Duration::from_millis(1),
        first_byte_timeout: Duration::ZERO,
        idle_timeout: Duration::ZERO,
        compactor: None,
        gate: None,
        steering_messages: None,
        follow_up_messages: None,
        prompts_are_steering: false,
        notice: None,
        transform_context: None,
        convert_to_llm: None,
        next_model: None,
        tool_output_middleware: None,
        rewrite_tool_args: None,
        raise_max_tokens_on_cut_off: false,
        api_key: None,
        get_api_key: None,
        session_id: None,
        thinking_budgets: None,
    }
}

fn start(config: Config) -> Run {
    let prompt = Message::User(UserContent::Text("hi".into()));
    Run::start(Cancel::new(), config, vec![prompt])
}

fn finish(run: &Run, act: impl Fn(&Event)) -> RunResult {
    let deadline = Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match run.events().recv_timeout(left).expect("the run ends") {
            Event::AgentEnd(result) => return result,
            event => act(&event),
        }
    }
}

fn text(result: &RunResult) -> &str {
    match result.final_message.parts.last() {
        Some(ContentPart::Text(part)) => &part.text,
        other => panic!("the reply ends with {other:?}, want text"),
    }
}

fn frames(events: &[Value]) -> String {
    events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect()
}

fn answer(body: &str, input: u64, output: u64) -> Reply {
    let events = frames(&[
        json!({"choices": [{"delta": {"content": body}}]}),
        json!({"choices": [{"delta": {}, "finish_reason": "stop"}],
               "usage": {"prompt_tokens": input, "completion_tokens": output}}),
    ]);
    Reply::Send(200, events + "data: [DONE]\n\n")
}

fn calls_read() -> Reply {
    let call = json!({"index": 0, "id": "call_1", "type": "function",
                      "function": {"name": "read", "arguments": "{\"path\":\"a\"}"}});
    let events = frames(&[
        json!({"choices": [{"delta": {"tool_calls": [call]}}]}),
        json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}],
               "usage": {"prompt_tokens": 5, "completion_tokens": 2}}),
    ]);
    Reply::Send(200, events + "data: [DONE]\n\n")
}

#[test]
fn a_run_calls_a_tool_and_answers_from_its_result_over_the_provider_wire() {
    let (base, seen) = serve(vec![calls_read(), answer("done", 7, 3)]);
    let mut config = config(streamer(COMPLETIONS, Some(KEY)), COMPLETIONS, &base);
    config.session_id = Some("ses-1".into());
    config.system_prompt = Some("Be brief.".into());
    config.tools = vec![Tool {
        name: "read".into(),
        description: "Read a file".into(),
        parameters: json!({"type": "object"}),
    }];
    let run = start(config);
    let result = finish(&run, |event| {
        if let Event::ToolCallRequested(call) = event {
            assert_eq!(
                (call.name.as_str(), call.arguments.as_str()),
                ("read", "{\"path\":\"a\"}")
            );
            let contents = ToolResult {
                parts: vec![ContentPart::Text(TextPart {
                    text: "file contents".into(),
                })],
                ..ToolResult::default()
            };
            run.resolve_tool(&call.id, contents).unwrap();
        }
    });

    assert_eq!((text(&result), result.turns), ("done", 2));
    assert_eq!(result.termination, Termination::Clean);
    assert_eq!(
        (result.usage.input_tokens, result.usage.output_tokens),
        (12, 5)
    );
    let first = seen.recv_timeout(WAIT).unwrap();
    assert!(
        first.head.starts_with("POST /v1/chat/completions "),
        "{}",
        first.head
    );
    assert_eq!(first.header("authorization"), Some("Bearer sk-oxap-test"));
    assert_eq!(first.header("x-session"), Some("ses-1"));
    assert_eq!(
        first.body["messages"][0],
        json!({"role": "system", "content": "Be brief."})
    );
    assert_eq!(first.body["model"], "local-model");
    assert_eq!(first.body["tools"][0]["function"]["name"], "read");
    let second = seen.recv_timeout(WAIT).unwrap();
    let messages = second.body["messages"].as_array().unwrap();
    let reply = messages.last().unwrap();
    assert_eq!(reply["tool_call_id"], "call_1");
    assert!(reply["content"].to_string().contains("file contents"));
}

#[test]
fn the_run_key_is_sent_ahead_of_the_resolved_credential() {
    let (base, seen) = serve(vec![answer("ok", 1, 1)]);
    let mut config = config(streamer(COMPLETIONS, Some(KEY)), COMPLETIONS, &base);
    config.api_key = Some("sk-run".into());
    finish(&start(config), |_| {});
    let seen = seen.recv_timeout(WAIT).unwrap();
    assert_eq!(seen.header("authorization"), Some("Bearer sk-run"));
}

#[test]
fn a_turn_that_cannot_be_sent_ends_the_run_with_its_reason_and_no_request() {
    for (key, api, reason) in [
        (
            None,
            COMPLETIONS,
            "this provider needs a credential and none resolved",
        ),
        (
            Some(KEY),
            "carrier-pigeon",
            "this endpoint does not serve the carrier-pigeon wire",
        ),
    ] {
        let (base, seen) = serve(vec![answer("unreachable", 1, 1)]);
        let result = finish(&start(config(streamer(api, key), api, &base)), |_| {});
        assert_eq!(result.final_message.stop_reason, StopReason::Error);
        assert_eq!(text(&result), reason);
        assert!(seen.try_recv().is_err(), "{reason}");
    }
}

#[test]
fn a_provider_refusal_ends_the_run_with_the_provider_reason() {
    let body = json!({"error": {"message": "bad key"}}).to_string();
    let (base, seen) = serve(vec![Reply::Send(401, body), answer("unreachable", 1, 1)]);
    let result = finish(
        &start(config(streamer(COMPLETIONS, Some(KEY)), COMPLETIONS, &base)),
        |_| {},
    );
    assert_eq!(result.final_message.stop_reason, StopReason::Error);
    assert_eq!(text(&result), "local request failed: HTTP 401 (bad key)");
    assert_eq!(seen.try_iter().count(), 1);
}

#[test]
fn cancelling_a_run_stops_a_reply_the_provider_is_still_sending() {
    let partial = frames(&[json!({"choices": [{"delta": {"content": "par"}}]})]);
    let (base, _seen) = serve(vec![Reply::Hold(partial)]);
    let run = start(config(streamer(COMPLETIONS, Some(KEY)), COMPLETIONS, &base));
    let result = finish(&run, |event| {
        if let Event::TextDelta(delta) = event {
            assert_eq!(delta, "par");
            run.cancel();
        }
    });
    assert_eq!(result.termination, Termination::Cancelled);
}

#[test]
fn a_provider_that_never_answers_is_asked_again_and_fails_as_a_first_byte_timeout() {
    let (base, seen) = serve(vec![Reply::Silent, Reply::Silent, Reply::Silent]);
    let mut config = config(streamer(COMPLETIONS, Some(KEY)), COMPLETIONS, &base);
    config.first_byte_timeout = Duration::from_millis(200);
    let result = finish(&start(config), |_| {});
    assert_eq!(
        text(&result),
        "the provider timed out before the first byte"
    );
    assert_eq!(seen.try_iter().count(), 3);
}

#[test]
fn the_reasoning_level_reaches_each_wire_as_its_own_setting() {
    let anthropic = frames(&[
        json!({"type": "message_start", "message": {"usage": {"input_tokens": 4}}}),
        json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "ok"}}),
        json!({"type": "content_block_stop", "index": 0}),
        json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 2}}),
        json!({"type": "message_stop"}),
    ]);
    for (wire, level, reply, pointer, want) in [
        (
            ANTHROPIC,
            "high",
            Reply::Send(200, anthropic.clone()),
            "/thinking/budget_tokens",
            json!(3000),
        ),
        (
            ANTHROPIC,
            "max",
            Reply::Send(200, anthropic),
            "/thinking/budget_tokens",
            json!(8191),
        ),
        (
            COMPLETIONS,
            "minimal",
            answer("ok", 1, 1),
            "/reasoning_effort",
            json!("low"),
        ),
        (
            COMPLETIONS,
            "max",
            answer("ok", 1, 1),
            "/reasoning_effort",
            json!("high"),
        ),
    ] {
        let (base, seen) = serve(vec![reply]);
        let mut config = config(streamer(wire, Some(KEY)), wire, &base);
        config.model.reasoning = true;
        config.model.compat = Some(CompatOptions {
            supports_reasoning_effort: Some(true),
            ..CompatOptions::default()
        });
        config.options.max_tokens = Some(8192);
        config.options.reasoning_effort = Some(level.into());
        config.thinking_budgets = Some(ThinkingBudgets {
            high: Some(3000),
            ..ThinkingBudgets::default()
        });
        let result = finish(&start(config), |_| {});
        assert_eq!(text(&result), "ok", "{wire} {level}");
        let seen = seen.recv_timeout(WAIT).unwrap();
        assert_eq!(
            seen.body.pointer(pointer),
            Some(&want),
            "{wire} {level}: {}",
            seen.body
        );
    }
}

#[test]
fn each_turn_uses_the_runner_that_is_current_when_it_starts() {
    let (base, seen) = serve(vec![calls_read(), answer("ok", 1, 1)]);
    let turns = AtomicUsize::new(0);
    let streamer = ProviderStreamer::new(move || {
        let turn = turns.fetch_add(1, Ordering::SeqCst);
        Arc::new(runner(COMPLETIONS, Some(["sk-old", "sk-new"][turn])))
    });
    let run = start(config(streamer, COMPLETIONS, &base));
    finish(&run, |event| {
        if let Event::ToolCallRequested(call) = event {
            run.resolve_tool(&call.id, ToolResult::default()).unwrap();
        }
    });
    let keys: Vec<_> = seen
        .try_iter()
        .map(|seen| seen.header("authorization").unwrap().to_owned())
        .collect();
    assert_eq!(keys, ["Bearer sk-old", "Bearer sk-new"]);
}

#[test]
fn an_anonymous_model_without_a_base_url_is_sent_to_the_catalog_endpoint() {
    let (base, seen) = serve(vec![answer("ok", 1, 1)]);
    let mut runner = runner(COMPLETIONS, None);
    runner.catalog.providers[0].endpoints[0].base_url = base.clone();
    let runner = Arc::new(runner);
    let streamer = ProviderStreamer::new(move || runner.clone());
    let mut config = config(streamer, COMPLETIONS, &base);
    config.model.base_url = None;
    config.model.allows_anonymous = true;
    assert_eq!(text(&finish(&start(config), |_| {})), "ok");
    assert_eq!(seen.try_iter().count(), 1);
}
