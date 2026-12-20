use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use oxap_inference_serve::{
    CreateRequest, Envelope, Runner, CODE_ABORTED, CODE_CREDENTIAL_REJECTED,
    CODE_PROVIDER_UNAVAILABLE, CODE_RATE_LIMITED,
};
use oxap_provider::{
    conversation_id, ContentPart, Context, EventKind, ImagePart, ListedModel, Message, Model,
    Reading, ToolResult, UsageStatus, UserContent,
};
use oxap_provider_catalog::{
    Catalog, Endpoint, EnvironmentValue, HeaderValue, Provider, StoredCredential,
};
use serde_json::Value;

const KEY: &str = "sk-oxap-test";

struct Seen {
    head: String,
    body: String,
}

struct Reply {
    status: u16,
    body: String,
    hold: Option<mpsc::Receiver<()>>,
    headers: &'static str,
}

fn reply(status: u16, body: &str) -> Reply {
    Reply {
        status,
        body: body.into(),
        hold: None,
        headers: "",
    }
}

fn read_request(stream: &mut TcpStream) -> Seen {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let read = stream.read(&mut buffer).unwrap_or(0);
        data.extend_from_slice(&buffer[..read]);
        let text = String::from_utf8_lossy(&data).to_string();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|value| value.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            if body.len() >= length || read == 0 {
                return Seen {
                    head: head.into(),
                    body: body.into(),
                };
            }
        } else if read == 0 {
            return Seen {
                head: text,
                body: String::new(),
            };
        }
    }
}

fn serve(reply: Reply) -> (String, mpsc::Receiver<Seen>) {
    serve_each(vec![reply])
}

fn serve_each(mut replies: Vec<Reply>) -> (String, mpsc::Receiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        replies.reverse();
        let mut last = (0, String::new());
        while let Ok((mut stream, _)) = listener.accept() {
            let seen = read_request(&mut stream);
            let _ = sender.send(seen);
            let (status, body, hold, headers) = match replies.pop() {
                Some(reply) => {
                    last = (reply.status, reply.body.clone());
                    (reply.status, reply.body, reply.hold, reply.headers)
                }
                None => (last.0, last.1.clone(), None, ""),
            };
            let head = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: text/event-stream\r\n{headers}connection: close\r\n\r\n"
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(body.as_bytes());
            let _ = stream.flush();
            if let Some(hold) = hold {
                let _ = hold.recv_timeout(Duration::from_secs(5));
            }
        }
    });
    (base, receiver)
}

fn runner_at(base: &str, wire: &str) -> Runner {
    Runner {
        catalog: Catalog {
            providers: vec![Provider {
                id: "deepseek".into(),
                auth: vec!["api_key".into()],
                credential_env: vec!["DEEPSEEK_API_KEY".into()],
                wires: vec![wire.into()],
                endpoints: vec![Endpoint {
                    wire: wire.into(),
                    base_url: base.into(),
                    ..Endpoint::default()
                }],
                headers: BTreeMap::from([(
                    "x-oxap-tenant".to_owned(),
                    HeaderValue::Literal("t1".into()),
                )]),
                ..Provider::default()
            }],
        },
        environment: vec![EnvironmentValue::new("DEEPSEEK_API_KEY", KEY)],
        models: vec![ListedModel {
            model: Model {
                id: "deepseek-v4-pro".into(),
                api: wire.into(),
                provider: "deepseek".into(),
                base_url: Some(base.into()),
                ..Model::default()
            },
            name: "deepseek-v4-pro".into(),
            context_window: 0,
            image_input: false,
            discovered: false,
            published: Default::default(),
        }],
        new_id: Some(Box::new(|| "i1".into())),
        now: Some(std::sync::Arc::new(|| 1)),
        max_retry_delay_ms: Some(0),
        ..Runner::default()
    }
}

fn oxap_wire(wire: &str) -> String {
    match wire {
        "openai-completions" => "openai-chat-completions".into(),
        "google-generative-ai" | "google-gemini-cli" => format!("other:{wire}"),
        "ollama" => "other:ollama-chat".into(),
        _ => wire.into(),
    }
}

fn run(runner: &Runner, payload: &str, cancelled: &dyn Fn() -> bool) -> Vec<Envelope> {
    let request: CreateRequest = serde_json::from_str(payload).unwrap();
    let mut out = Vec::new();
    let launch = runner
        .create("c0", &request, &mut |envelope| out.push(envelope))
        .expect("the create launches");
    runner.stream(launch, cancelled, &mut |envelope| out.push(envelope));
    out
}

fn hello(wire: &str) -> String {
    format!(
        r#"{{"model_ref":"deepseek/{}@deepseek-v4-pro","messages":[{{"role":"user","content":"hi"}}]}}"#,
        oxap_wire(wire)
    )
}

fn payload(envelope: &Envelope) -> Value {
    serde_json::from_str(envelope.payload.get()).unwrap()
}

fn settled(out: &[Envelope]) -> (String, Value) {
    let last = out.last().unwrap();
    (last.kind.clone(), payload(last))
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

#[test]
fn both_wires_post_the_built_body_with_their_credential_and_the_catalog_headers() {
    for (wire, path, auth, value) in [
        (
            "openai-completions",
            "/v1/chat/completions",
            "authorization",
            "Bearer sk-oxap-test",
        ),
        ("anthropic-messages", "/v1/messages", "x-api-key", KEY),
    ] {
        let (base, seen) = serve(reply(500, ""));
        let runner = runner_at(&base, wire);
        let payload = format!(
            r#"{{"model_ref":"deepseek/{}@deepseek-v4-pro","messages":[{{"role":"user","content":"hi"}}],"max_output_tokens":100,"temperature":0.25,"tool_choice":{{"function":"read"}},"tools":[{{"name":"read","input_schema":{{"type":"object"}}}}]}}"#,
            oxap_wire(wire)
        );
        run(&runner, &payload, &|| false);
        let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            seen.head.starts_with(&format!("POST {path} ")),
            "{wire}: {}",
            seen.head
        );
        assert_eq!(header(&seen.head, auth), Some(value), "{wire}");
        assert_eq!(header(&seen.head, "x-oxap-tenant"), Some("t1"), "{wire}");
        assert_eq!(
            header(&seen.head, "accept"),
            Some("text/event-stream"),
            "{wire}"
        );
        assert_eq!(
            header(&seen.head, "content-type"),
            Some("application/json"),
            "{wire}"
        );
        let body: Value = serde_json::from_str(&seen.body).unwrap();
        let tokens = body
            .get("max_tokens")
            .or_else(|| body.get("max_completion_tokens"));
        assert_eq!(tokens, Some(&Value::from(100)), "{wire}: {body}");
        assert_eq!(body["temperature"], 0.25, "{wire}");
        assert!(
            body["tool_choice"].to_string().contains(r#""read""#),
            "{wire}"
        );
    }
}

#[test]
fn an_endpoint_asking_for_a_session_header_gets_the_conversation_id_on_both_wires() {
    let opening = Context {
        messages: vec![Message::User(UserContent::Text("hi".into()))],
        ..Context::default()
    };
    let expected = conversation_id(None, &opening);
    for wire in ["openai-completions", "anthropic-messages"] {
        let (base, seen) = serve(reply(500, ""));
        let mut runner = runner_at(&base, wire);
        runner.catalog.providers[0].endpoints[0].session_header = "x-opencode-session".into();
        run(&runner, &hello(wire), &|| false);
        let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            header(&seen.head, "x-opencode-session"),
            Some(expected.as_str()),
            "{wire}: {}",
            seen.head
        );

        let (base, seen) = serve(reply(500, ""));
        run(&runner_at(&base, wire), &hello(wire), &|| false);
        let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(header(&seen.head, "x-opencode-session"), None, "{wire}");
    }
}

#[test]
fn an_endpoint_asking_for_a_session_header_gets_the_oxap_user_agent_on_both_wires() {
    let ours = format!("oxap/{}", env!("CARGO_PKG_VERSION"));
    for wire in ["openai-completions", "anthropic-messages"] {
        let (base, seen) = serve(reply(500, ""));
        let mut runner = runner_at(&base, wire);
        runner.catalog.providers[0].endpoints[0].session_header = "x-opencode-session".into();
        run(&runner, &hello(wire), &|| false);
        let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            header(&seen.head, "user-agent"),
            Some(ours.as_str()),
            "{wire}"
        );

        let (base, seen) = serve(reply(500, ""));
        run(&runner_at(&base, wire), &hello(wire), &|| false);
        let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(header(&seen.head, "user-agent"), None, "{wire}");
    }
}

#[test]
fn kimi_completions_requests_carry_the_claude_code_user_agent() {
    let wire = "openai-completions";
    let (base, seen) = serve(reply(500, ""));
    let mut runner = runner_at(&base, wire);
    runner.catalog.providers[0].id = "kimi".into();
    runner.catalog.providers[0].endpoints[0].session_header = "x-opencode-session".into();
    runner.models[0].model.provider = "kimi".into();
    let payload = hello(wire).replace("deepseek/", "kimi/");
    run(&runner, &payload, &|| false);
    let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(
        header(&seen.head, "user-agent"),
        Some("claude-code/0.1.0"),
        "{}",
        seen.head
    );
}

#[test]
fn copilot_completions_send_versioned_headers_and_the_unversioned_chat_path() {
    let cases = [
        ("github-copilot", "user", None, "/chat/completions"),
        ("github-copilot", "assistant", None, "/chat/completions"),
        ("github-copilot", "user", Some("user"), "/chat/completions"),
        ("github-copilot", "user", Some("tool"), "/chat/completions"),
        ("deepseek", "user", None, "/v1/chat/completions"),
    ];
    for (provider, role, image_in, path) in cases {
        let (base, seen) = serve(reply(
            200,
            concat!(
                "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"}}]}\n\n",
                "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n",
            ),
        ));
        let mut runner = runner_at(&base, "openai-completions");
        let copilot = provider == "github-copilot";
        runner.catalog.providers[0].id = provider.into();
        if copilot {
            runner.catalog.providers[0].auth = vec!["oauth".into()];
        }
        runner.models[0].model.provider = provider.into();
        runner.environment.clear();
        runner.stored = Some(Box::new(move |_| {
            Some(StoredCredential {
                api_key: (!copilot).then(|| KEY.into()),
                oauth_access: copilot.then(|| KEY.into()),
            })
        }));
        let request = serde_json::from_value(serde_json::json!({
            "model_ref": format!("{provider}/openai-chat-completions@deepseek-v4-pro"),
            "messages": [{"role": role, "content": "hi"}]
        }))
        .unwrap();
        let mut out = Vec::new();
        let mut launch = runner
            .create("c0", &request, &mut |event| out.push(event))
            .unwrap_or_else(|| panic!("create did not launch: {}", out.last().unwrap().to_json()));
        if let Some(image_in) = image_in {
            let parts = vec![ContentPart::Image(ImagePart {
                data: "aGk=".into(),
                media_type: "image/png".into(),
            })];
            launch.turn.conversation.messages.push(match image_in {
                "user" => Message::User(UserContent::Parts(parts)),
                _ => Message::ToolResult(ToolResult {
                    tool_call_id: "call_1".into(),
                    parts,
                    ..ToolResult::default()
                }),
            });
        }
        runner.stream(launch, &|| false, &mut |event| out.push(event));
        let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        let request_line = seen.head.lines().next().unwrap();
        assert_eq!(request_line, format!("POST {path} HTTP/1.1"), "{provider}");
        assert_eq!(
            header(&seen.head, "authorization"),
            Some("Bearer sk-oxap-test")
        );
        assert_eq!(header(&seen.head, "x-oxap-tenant"), Some("t1"));
        for (name, value) in [
            ("user-agent", "GitHubCopilotChat/0.35.0"),
            ("editor-version", "vscode/1.107.0"),
            ("editor-plugin-version", "copilot-chat/0.35.0"),
            ("copilot-integration-id", "vscode-chat"),
            ("x-github-api-version", "2026-08-01"),
            ("openai-intent", "conversation-edits"),
            (
                "x-initiator",
                if role == "assistant" { "agent" } else { "user" },
            ),
        ] {
            assert_eq!(
                header(&seen.head, name),
                copilot.then_some(value),
                "{provider}: {name}"
            );
        }
        assert_eq!(
            header(&seen.head, "copilot-vision-request"),
            image_in.map(|_| "true")
        );
        let (kind, held) = settled(&out);
        assert_eq!(kind, "inference.completed", "{held}");
        assert!(held.to_string().contains("hello"), "{held}");
        println!("{provider} {role} {image_in:?}: {request_line}, {kind}");
    }
    println!("requests=5");
}

fn unread(provider_id: &str) -> Reading {
    Reading {
        provider_id: provider_id.into(),
        usage_status: UsageStatus::Unavailable,
        meters: vec![],
    }
}

fn remaining_of(reading: &Reading) -> Vec<(&str, Option<&str>)> {
    reading
        .meters
        .iter()
        .map(|meter| (meter.id.as_str(), meter.remaining.as_deref()))
        .collect()
}

#[test]
fn every_attempt_records_the_rate_limits_its_response_carries() {
    for (wire, limits, expected) in [
        (
            "anthropic-messages",
            "anthropic-ratelimit-requests-remaining: 0\r\n",
            vec![("requests", Some("0"))],
        ),
        (
            "openai-completions",
            "x-ratelimit-remaining-tokens: 0\r\n",
            vec![("tokens", Some("0"))],
        ),
        (
            "openai-responses",
            "x-ratelimit-remaining-tokens: 0\r\n",
            vec![("tokens", Some("0"))],
        ),
        (
            "google-generative-ai",
            "x-ratelimit-remaining-tokens: 0\r\n",
            vec![],
        ),
    ] {
        let limited = Reply {
            headers: limits,
            ..reply(429, "")
        };
        let (base, seen) = serve_each(vec![limited, reply(400, "")]);
        let runner = runner_at(&base, wire);
        let out = run(&runner, &hello(wire), &|| false);
        assert_eq!(settled(&out).0, "inference.failed", "{wire}");
        assert_eq!(seen.try_iter().count(), 2, "{wire}");
        let reading = runner.rates.merge(unread("deepseek"), KEY, 1);
        assert_eq!(remaining_of(&reading), expected, "{wire}");
    }
}

#[test]
fn copilot_retries_an_auth_refusal_with_the_renewed_login() {
    let (base, seen) = serve_each(vec![
        Reply {
            headers: "x-ratelimit-remaining-requests: 1\r\n",
            ..reply(401, r#"{"error":{"message":"token expired"}}"#)
        },
        Reply {
            headers: "x-ratelimit-remaining-requests: 2\r\n",
            ..reply(
                200,
                "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"}}]}\n\ndata: [DONE]\n\n",
            )
        },
    ]);
    let wire = "openai-completions";
    let mut runner = runner_at(&base, wire);
    runner.catalog.providers[0].id = "github-copilot".into();
    runner.catalog.providers[0].auth = vec!["oauth".into()];
    runner.models[0].model.provider = "github-copilot".into();
    runner.environment.clear();
    runner.stored = Some(Box::new(|_| {
        Some(StoredCredential {
            api_key: None,
            oauth_access: Some("old-copilot-fixture".into()),
        })
    }));
    runner.copilot_credential = Some(std::sync::Arc::new(|_, rejected| match rejected {
        None => Ok("old-copilot-fixture".into()),
        Some("old-copilot-fixture") => Ok("renewed-copilot-fixture".into()),
        _ => panic!("only the original credential can be renewed"),
    }));
    let out = run(
        &runner,
        &hello(wire).replace("deepseek/", "github-copilot/"),
        &|| false,
    );
    let (kind, payload) = settled(&out);
    assert_eq!(kind, "inference.completed", "{payload}");
    let requests: Vec<_> = seen.try_iter().collect();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        header(&requests[0].head, "authorization"),
        Some("Bearer old-copilot-fixture")
    );
    assert_eq!(
        header(&requests[1].head, "authorization"),
        Some("Bearer renewed-copilot-fixture")
    );
    for (key, remaining) in [
        ("old-copilot-fixture", "1"),
        ("renewed-copilot-fixture", "2"),
    ] {
        let reading = runner.rates.merge(unread("github-copilot"), key, 1);
        assert_eq!(remaining_of(&reading), [("requests", Some(remaining))]);
    }
    println!("requests=2 terminal={kind}");
}

#[test]
fn a_streamed_reply_settles_completed_with_its_text() {
    let (base, _seen) = serve(reply(
        200,
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
    ));
    let runner = runner_at(&base, "openai-completions");
    let out = run(&runner, &hello("openai-completions"), &|| false);
    let (kind, held) = settled(&out);
    assert_eq!(kind, "inference.completed", "{held}");
    assert!(held.to_string().contains("hello"), "{held}");
    assert_eq!(out[0].kind, "inference.create.response");
}

#[test]
fn a_responses_request_posts_the_responses_body_and_settles_completed_with_its_text() {
    let wire = "openai-responses";
    let (base, seen) = serve(reply(
        200,
        concat!(
            "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_1\"}}\n\n",
            "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"hel\"}\n\n",
            "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"lo\"}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"usage\":{\"input_tokens\":3,\"output_tokens\":2}}}\n\n",
        ),
    ));
    let out = run(&runner_at(&base, wire), &hello(wire), &|| false);
    let (kind, held) = settled(&out);
    assert_eq!(kind, "inference.completed", "{held}");
    assert!(held.to_string().contains("hello"), "{held}");
    let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(
        seen.head.starts_with("POST /v1/responses "),
        "{}",
        seen.head
    );
    assert_eq!(
        header(&seen.head, "authorization"),
        Some("Bearer sk-oxap-test")
    );
    assert_eq!(header(&seen.head, "x-oxap-tenant"), Some("t1"));
    let body: Value = serde_json::from_str(&seen.body).unwrap();
    assert_eq!(body["model"], "deepseek-v4-pro", "{body}");
    assert_eq!(body["stream"], true, "{body}");
    assert!(body["input"].to_string().contains("hi"), "{body}");
}

#[test]
fn an_azure_deployment_accepts_the_public_responses_wire_and_uses_an_api_key() {
    let (base, seen) = serve(reply(
        200,
        concat!(
            "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_1\"}}\n\n",
            "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"hello\"}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\"}}\n\n",
        ),
    ));
    let mut runner = runner_at(
        &format!("{base}/openai/v1"),
        oxap_provider::AZURE_OPENAI_RESPONSES_API,
    );
    runner.catalog.providers[0].id = "azure".into();
    runner.models[0].model.provider = "azure".into();
    let request = hello("openai-responses").replace("deepseek/", "azure/");
    let out = run(&runner, &request, &|| false);
    let (kind, held) = settled(&out);
    assert_eq!(kind, "inference.completed", "{held}");
    assert!(held.to_string().contains("hello"), "{held}");
    let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(seen.head.starts_with("POST /openai/v1/responses "));
    assert_eq!(header(&seen.head, "api-key"), Some(KEY));
    assert_eq!(header(&seen.head, "authorization"), None);
    assert_eq!(header(&seen.head, "x-oxap-tenant"), Some("t1"));
}

#[test]
fn a_google_request_posts_the_generate_content_body_and_settles_completed_with_its_text() {
    for wire in ["google-generative-ai", "google-gemini-cli"] {
        let (base, seen) = serve(reply(
            200,
            concat!(
                "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"hel\"}]}}]}\n\n",
                "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"lo\"}]},\"finishReason\":\"STOP\"}],",
                "\"usageMetadata\":{\"promptTokenCount\":3,\"candidatesTokenCount\":2}}\n\n",
            ),
        ));
        let payload = hello(wire).replace(r#""messages""#, r#""temperature":0.25,"messages""#);
        let out = run(&runner_at(&base, wire), &payload, &|| false);
        let (kind, held) = settled(&out);
        assert_eq!(kind, "inference.completed", "{wire}: {held}");
        assert!(held.to_string().contains("hello"), "{wire}: {held}");
        let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            seen.head
                .starts_with("POST /v1beta/models/deepseek-v4-pro:streamGenerateContent?alt=sse "),
            "{wire}: {}",
            seen.head
        );
        assert_eq!(header(&seen.head, "x-goog-api-key"), Some(KEY), "{wire}");
        assert_eq!(header(&seen.head, "authorization"), None, "{wire}");
        assert_eq!(header(&seen.head, "x-oxap-tenant"), Some("t1"), "{wire}");
        let body: Value = serde_json::from_str(&seen.body).unwrap();
        assert!(
            body["contents"].to_string().contains("hi"),
            "{wire}: {body}"
        );
        assert_eq!(
            body["generationConfig"]["temperature"], 0.25,
            "{wire}: {body}"
        );
    }
}

#[test]
fn an_ollama_request_posts_the_chat_body_and_settles_completed_with_its_ndjson_text() {
    let wire = "ollama";
    let (base, seen) = serve(reply(
        200,
        concat!(
            "{\"message\":{\"role\":\"assistant\",\"content\":\"hel\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"lo\"},\"done\":true,",
            "\"done_reason\":\"stop\",\"prompt_eval_count\":3,\"eval_count\":2}\n",
        ),
    ));
    let payload = hello(wire).replace(r#""messages""#, r#""temperature":0.25,"messages""#);
    let out = run(&runner_at(&base, wire), &payload, &|| false);
    let (kind, held) = settled(&out);
    assert_eq!(kind, "inference.completed", "{held}");
    assert!(held.to_string().contains("hello"), "{held}");
    let seen = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(seen.head.starts_with("POST /api/chat "), "{}", seen.head);
    assert_eq!(
        header(&seen.head, "authorization"),
        Some("Bearer sk-oxap-test")
    );
    assert_eq!(header(&seen.head, "x-oxap-tenant"), Some("t1"));
    assert_eq!(header(&seen.head, "accept"), Some("*/*"), "{}", seen.head);
    let body: Value = serde_json::from_str(&seen.body).unwrap();
    assert_eq!(body["model"], "deepseek-v4-pro", "{body}");
    assert!(body["messages"].to_string().contains("hi"), "{body}");
    assert_eq!(body["options"]["temperature"], 0.25, "{body}");
}

#[test]
fn a_refused_request_fails_with_the_providers_status_and_error() {
    let completions = "openai-completions";
    let anthropic = "anthropic-messages";
    let cases = [
        (
            completions,
            401,
            r#"{"error":{"message":"bad key","type":"authentication_error"}}"#,
            "deepseek request failed: HTTP 401 (authentication_error: bad key)",
            CODE_CREDENTIAL_REJECTED,
        ),
        (
            completions,
            401,
            r#"{"error":{"type":"overloaded"}}"#,
            "deepseek request failed: HTTP 401 (overloaded)",
            CODE_CREDENTIAL_REJECTED,
        ),
        (
            completions,
            429,
            r#"{"error":"plain"}"#,
            "deepseek request failed: HTTP 429 (plain)",
            CODE_RATE_LIMITED,
        ),
        (
            completions,
            500,
            r#"{"error":null,"detail":"ignored"}"#,
            "deepseek request failed: HTTP 500",
            CODE_PROVIDER_UNAVAILABLE,
        ),
        (
            completions,
            500,
            r#"{"detail":"from detail"}"#,
            "deepseek request failed: HTTP 500 (from detail)",
            CODE_PROVIDER_UNAVAILABLE,
        ),
        (
            completions,
            500,
            r#"{"message":"from message"}"#,
            "deepseek request failed: HTTP 500 (from message)",
            CODE_PROVIDER_UNAVAILABLE,
        ),
        (
            completions,
            500,
            "not json",
            "deepseek request failed: HTTP 500",
            CODE_PROVIDER_UNAVAILABLE,
        ),
        (
            anthropic,
            401,
            r#"{"error":{"message":"bad key","type":"authentication_error"}}"#,
            "anthropic request failed: HTTP 401 (check ANTHROPIC_API_KEY is valid) (authentication_error: bad key)",
            CODE_CREDENTIAL_REJECTED,
        ),
        (
            anthropic,
            401,
            r#"{"error":{"type":"overloaded"}}"#,
            "anthropic request failed: HTTP 401 (check ANTHROPIC_API_KEY is valid)",
            CODE_CREDENTIAL_REJECTED,
        ),
        (
            anthropic,
            529,
            r#"{"error":{"message":"Overloaded"}}"#,
            "anthropic request failed: HTTP 529 (Overloaded)",
            CODE_PROVIDER_UNAVAILABLE,
        ),
        (
            completions,
            400,
            r#"{"error":{"type":"invalid_request_error","message":"max_tokens is too large: 32768"}}"#,
            "deepseek request failed: HTTP 400 (invalid_request_error: max_tokens is too large: 32768); set this model's max_tokens in providers.json",
            CODE_PROVIDER_UNAVAILABLE,
        ),
        (
            completions,
            400,
            r#"{"detail":"'max_completion_tokens' is too large"}"#,
            "deepseek request failed: HTTP 400 ('max_completion_tokens' is too large); set this model's max_tokens in providers.json",
            CODE_PROVIDER_UNAVAILABLE,
        ),
        (
            anthropic,
            400,
            r#"{"error":{"type":"invalid_request_error","message":"max_tokens: 64000 > 32000, which is the maximum allowed"}}"#,
            "anthropic request failed: HTTP 400 (invalid_request_error: max_tokens: 64000 > 32000, which is the maximum allowed); set this model's max_tokens in providers.json",
            CODE_PROVIDER_UNAVAILABLE,
        ),
    ];
    for (wire, status, body, message, code) in cases {
        let (base, _seen) = serve(reply(status, body));
        let out = run(&runner_at(&base, wire), &hello(wire), &|| false);
        let (kind, held) = settled(&out);
        assert_eq!(kind, "inference.failed", "{body}");
        assert_eq!(held["error"]["message"], message, "{body}");
        assert_eq!(held["error"]["code"], code, "{body}");
    }
}

#[test]
fn an_anthropic_reply_with_no_events_fails_with_the_error_its_body_carries() {
    let (base, _seen) = serve(reply(
        200,
        r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
    ));
    let wire = "anthropic-messages";
    let out = run(&runner_at(&base, wire), &hello(wire), &|| false);
    let (kind, held) = settled(&out);
    assert_eq!(kind, "inference.failed");
    assert_eq!(held["error"]["message"], "Overloaded");
}

fn requests(seen: &mpsc::Receiver<Seen>) -> usize {
    seen.recv_timeout(Duration::from_secs(5)).unwrap();
    1 + seen.try_iter().count()
}

#[test]
fn a_retryable_refusal_is_sent_again_and_the_retry_settles_completed() {
    let wire = "openai-completions";
    let (base, seen) = serve_each(vec![
        reply(503, r#"{"error":"busy"}"#),
        reply(
            200,
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"}}]}\n\ndata: [DONE]\n\n",
        ),
    ]);
    let out = run(&runner_at(&base, wire), &hello(wire), &|| false);
    let (kind, held) = settled(&out);
    assert_eq!(kind, "inference.completed", "{held}");
    assert_eq!(requests(&seen), 2);
}

#[test]
fn a_retryable_refusal_is_sent_three_more_times_and_a_400_once() {
    let wire = "openai-completions";
    for (status, sent) in [(503, 4), (500, 4), (400, 1)] {
        let (base, seen) = serve(reply(status, r#"{"error":"no"}"#));
        let out = run(&runner_at(&base, wire), &hello(wire), &|| false);
        let (kind, held) = settled(&out);
        assert_eq!(kind, "inference.failed", "{status}");
        assert_eq!(
            held["error"]["message"],
            format!("deepseek request failed: HTTP {status} (no)")
        );
        assert_eq!(requests(&seen), sent, "{status}");
    }
}

#[test]
fn a_429_has_its_own_budget_of_eight_more_tries() {
    let wire = "anthropic-messages";
    let (base, seen) = serve(reply(429, r#"{"error":{"message":"slow down"}}"#));
    let out = run(&runner_at(&base, wire), &hello(wire), &|| false);
    let (_, held) = settled(&out);
    assert_eq!(held["error"]["code"], CODE_RATE_LIMITED);
    assert_eq!(requests(&seen), 9);
}

#[test]
fn an_unreachable_provider_fails_naming_the_provider() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let wire = "openai-completions";
    let out = run(&runner_at(&base, wire), &hello(wire), &|| false);
    let (kind, held) = settled(&out);
    assert_eq!(kind, "inference.failed");
    assert_eq!(held["error"]["code"], CODE_PROVIDER_UNAVAILABLE);
    assert!(
        held["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("deepseek request failed: "),
        "{held}"
    );
}

#[test]
fn a_cancelled_create_settles_aborted() {
    for mid_stream in [false, true] {
        let (release, hold) = mpsc::channel();
        let (base, seen) = serve(Reply {
            status: 200,
            body: "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"par\"}}]}\n\n".into(),
            hold: Some(hold),
            headers: "",
        });
        let runner = runner_at(&base, "openai-completions");
        let request: CreateRequest = serde_json::from_str(&hello("openai-completions")).unwrap();
        let mut out = Vec::new();
        let launch = runner
            .create("c0", &request, &mut |envelope| out.push(envelope))
            .unwrap();
        let cancelled = Cell::new(!mid_stream);
        runner.stream(launch, &|| cancelled.get(), &mut |envelope| {
            if envelope.kind == "inference.part.delta" {
                cancelled.set(true);
            }
            out.push(envelope);
        });
        let _ = release.send(());
        let (kind, held) = settled(&out);
        assert_eq!(kind, "inference.failed", "mid_stream={mid_stream}");
        assert_eq!(
            held["error"]["code"], CODE_ABORTED,
            "mid_stream={mid_stream}"
        );
        let reached = seen.recv_timeout(Duration::from_millis(200)).is_ok();
        assert_eq!(
            reached, mid_stream,
            "a create cancelled first sends nothing"
        );
    }
}

#[test]
fn a_turn_is_sent_with_its_own_session_and_reports_provider_events() {
    let wire = "openai-completions";
    let body = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    );
    let (base, seen) = serve_each(vec![reply(200, body), reply(400, "")]);
    let mut runner = runner_at(&base, wire);
    runner.catalog.providers[0].endpoints[0].session_header = "x-session".into();
    let sent = |api: &str| {
        let mut model = runner.models[0].model.clone();
        model.api = api.into();
        let mut turn = runner.turn(model, Context::default(), None).unwrap();
        turn.session_id = Some("ses-1".into());
        let mut kinds = Vec::new();
        let outcome = runner.transmit(turn, &|| false, &mut |event| kinds.push(event.kind()));
        (outcome.map_err(|failure| failure.message), kinds)
    };

    let (outcome, kinds) = sent(wire);
    assert_eq!(outcome, Ok(()));
    assert_eq!(kinds.last(), Some(&EventKind::Done));
    let request = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(header(&request.head, "x-session"), Some("ses-1"));

    let refused = "deepseek request failed: HTTP 400".to_owned();
    assert_eq!(sent(wire), (Err(refused), Vec::new()));
    let unserved = "this endpoint does not serve the carrier-pigeon wire".to_owned();
    assert_eq!(sent("carrier-pigeon"), (Err(unserved), Vec::new()));
}

#[test]
fn a_stored_anthropic_login_reaches_an_overridden_address_only_when_the_override_forwards_it() {
    for forwards in [false, true] {
        let (base, seen) = serve(reply(400, r#"{"error":{"message":"fixture"}}"#));
        let file = serde_json::json!({"overrides": [{"id": "anthropic", "base_url": base,
                                                      "forwards_credential": forwards}]});
        let config =
            oxap_provider::custom::parse(&file.to_string(), Catalog::embedded(), &[]).unwrap();
        let mut runner = runner_at(&base, "anthropic-messages");
        runner.catalog = Catalog::embedded().clone();
        assert!(config.overrides[0].apply(&mut runner.catalog, &[]));
        runner.environment.clear();
        runner.models[0].model.provider = "anthropic".into();
        runner.stored = Some(Box::new(|_| {
            Some(StoredCredential {
                api_key: None,
                oauth_access: Some("login-fixture".into()),
            })
        }));
        runner.anthropic_credential = Some(std::sync::Arc::new(|url, _| match Catalog::embedded()
            .matches_oauth_base_url("anthropic", url)
        {
            true => Ok("login-fixture".into()),
            false => Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "origin",
            )),
        }));
        let asked = hello("anthropic-messages").replace("deepseek/", "anthropic/");
        let request: CreateRequest = serde_json::from_str(&asked).unwrap();
        let mut out = Vec::new();
        if let Some(launch) = runner.create("c0", &request, &mut |envelope| out.push(envelope)) {
            runner.stream(launch, &|| false, &mut |envelope| out.push(envelope));
        }
        assert_ne!(settled(&out).0, "inference.completed");
        let requests: Vec<_> = seen.try_iter().collect();
        let sent = requests
            .iter()
            .filter(|seen| seen.head.contains("login-fixture"));
        let sent = sent.count();
        match forwards {
            true => assert_eq!((requests.len(), sent), (1, 1), "forwarded"),
            false => assert!(requests.is_empty(), "withheld"),
        }
    }
}
