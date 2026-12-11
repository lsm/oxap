#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Output, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use oxap_provider::custom::{add_provider, delete_provider, NewAuth, NewProvider};
use oxap_provider_catalog::{Catalog, EnvironmentValue};
use serde_json::{json, Value};

const WAIT: Duration = Duration::from_secs(20);
const PEER: &str = r#"
import json, os, pathlib, sys
pathlib.Path(sys.argv[1]).write_text(str(os.getpid()))
for line in sys.stdin:
    message = json.loads(line)
    if 'id' not in message:
        continue
    result = {'initialize': {}, 'tools/list': {'tools': [{'name': 'echo'}]}}.get(message['method'])
    if result is None:
        text = os.environ['GREETING'] + ' ' + message['params']['arguments']['text']
        result = {'content': [{'type': 'text', 'text': text}]}
    print(json.dumps({'jsonrpc': '2.0', 'id': message['id'], 'result': result}), flush=True)
"#;

fn server(home: &Path, config: &Value, flags: &[&str]) -> Command {
    written(home, "service.json", &config.to_string(), flags)
}

fn written(home: &Path, name: &str, text: &str, flags: &[&str]) -> Command {
    let path = home.join(name);
    std::fs::write(&path, text).unwrap();
    let service = format!("oxap-test-{}", home.file_name().unwrap().to_str().unwrap());
    let mut command = Command::new(env!("CARGO_BIN_EXE_oxap-rust-hub"));
    command
        .args(["serve", "--config", path.to_str().unwrap()])
        .args(flags)
        .current_dir(home)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", home)
        .env("OXAP_KEYCHAIN_SERVICE", service)
        .stdin(Stdio::null());
    command
}

fn refused(config: &Value, flags: &[&str], code: i32) -> String {
    let home = tempfile::tempdir().unwrap();
    let Output {
        status,
        stdout,
        stderr,
    } = server(home.path(), config, flags).output().unwrap();
    let said = String::from_utf8(stderr).unwrap();
    assert_eq!(status.code(), Some(code), "{config}: {said}");
    assert!(stdout.is_empty(), "{config}");
    assert_eq!(std::fs::read_dir(&home).unwrap().count(), 1, "{config}");
    said
}

#[test]
fn a_document_the_shared_rules_refuse_exits_before_serving() {
    let cases = include_str!("../../../go/validation/testdata/service-invalid.json");
    let cases: Vec<Value> = serde_json::from_str(cases).unwrap();
    assert!(!cases.is_empty());
    for case in &cases {
        let said = refused(&case["config"], &[], 1);
        assert!(said.contains("service document"), "{case}: {said}");
    }
    let unnamed = json!({"agent": {"stdio": "raw", "adapter": "b", "adapters": {"memory": {}}}});
    assert!(refused(&unnamed, &[], 1).contains("agent.adapter names \"b\""));
    let secret = json!({"agent": {"stdio": "sk-secret"}});
    assert!(!refused(&secret, &[], 1).contains("sk-secret"));
}

#[test]
fn a_document_this_server_cannot_serve_is_unavailable_before_serving() {
    for (member, value) in [
        ("park_after", json!(1)),
        ("session_tool_sources", json!("grants")),
    ] {
        let mut config = json!({"agent": {"stdio": "multi_session", "session_history": "h"}});
        config["agent"][member] = value;
        let said = refused(&config, &[], 1);
        assert!(
            said.contains("unavailable") && said.contains(member),
            "{said}"
        );
    }
    let provider = json!({"provider": {"stdio": "raw"}});
    assert!(refused(&provider, &[], 1).contains("unavailable: provider"));
    let agent = |section: &str, entry: Value| json!({"agent": {"stdio": "multi_session", section: {"t": entry}}});
    for (config, member) in [
        (
            agent(
                "adapters",
                json!({"type": "codex", "model_provider": "openai"}),
            ),
            "t.model_provider",
        ),
        (
            agent(
                "tool_sources",
                json!({"kind": "remote", "auth": {"env": "TOKEN"}}),
            ),
            "t.auth",
        ),
        (
            agent(
                "tool_sources",
                json!({"kind": "remote", "headers": {"X-A": "b"}}),
            ),
            "t.headers",
        ),
    ] {
        let said = refused(&config, &[], 1);
        assert!(
            said.contains("unavailable") && said.contains(member),
            "{said}"
        );
    }
    let served = json!({"agent": {"stdio": "multi_session", "adapters": {"memory": {}}}});
    for flag in ["--stdio", "--addr=127.0.0.1:0", "--session-history=h"] {
        refused(&served, &[flag], 2);
    }
}

#[test]
fn a_missing_yaml_document_is_a_read_error() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("service.yaml");
    let mut command = Command::new(env!("CARGO_BIN_EXE_oxap-rust-hub"));
    let output = command.args(["serve", "--config"]).arg(&path).output();
    let output = output.unwrap();
    assert_eq!(output.status.code(), Some(1));
    let said = String::from_utf8(output.stderr).unwrap();
    assert!(said.contains("No such file"), "{said}");
}

#[test]
fn a_yaml_document_outside_the_strict_subset_exits_before_serving() {
    let deep = format!("{}0{}", "[".repeat(70), "]".repeat(70));
    let deep =
        format!("agent: {{stdio: multi_session, adapters: {{memory: {{agent_config: {deep}}}}}}}");
    for (text, diagnostic) in [
        (
            "{\"agent\":{},\"agent\":{}}",
            "line 1, column 13: duplicate mapping key",
        ),
        (
            "provider:\n  stdio: raw\n  \"stdio\": raw",
            "line 3, column 3: duplicate mapping key",
        ),
        (
            "provider: {stdio: raw, stdio: raw}",
            "duplicate mapping key",
        ),
        ("provider: &p {stdio: raw}", "unsupported YAML indicator"),
        ("provider: *p", "unsupported YAML indicator"),
        (
            "provider: !custom {stdio: raw}",
            "unsupported YAML indicator",
        ),
        ("provider: |\n  stdio: raw", "unsupported YAML indicator"),
        ("provider: {<<: {stdio: raw}}", "merge keys are unsupported"),
        (
            "provider: {stdio: raw}\n---\nprovider: {stdio: raw}",
            "another document",
        ),
        ("provider:\n\tstdio: raw", "tabs cannot indent a block"),
        ("provider: {stdio: \"raw}", "unterminated quoted string"),
        ("provider: {true: raw}", "mapping keys must be strings"),
        (
            "agent: {park_after: 99999999999999999999}",
            "outside the signed 64-bit range",
        ),
        ("agent: {stdio: raw extra}", "service document"),
        ("hub: null", "service document"),
        ("null", "must be an object"),
        (deep.as_str(), "nesting limit exceeded"),
    ] {
        let home = tempfile::tempdir().unwrap();
        let output = written(home.path(), "service.yaml", text, &[])
            .output()
            .unwrap();
        let said = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1), "{text}: {said}");
        assert!(output.stdout.is_empty(), "{text}");
        assert!(said.contains(diagnostic), "{text}: {said}");
    }
}

#[test]
fn a_yaml_document_serves_its_raw_adapter() {
    let home = tempfile::tempdir().unwrap();
    let text = "---\n# served\nagent:\n  stdio: 'raw'\n  adapter: \"two\"\n  adapters:\n    one: {type: memory}\n    two:\n      type: memory # scripted\n...\n";
    let mut command = written(home.path(), "service.yml", text, &[]);
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut serving = Serving(command.spawn().unwrap());
    let initialize = json!({"protocol": "oxap", "version": "0.2",
        "profile": "oxap.agent-control-core", "type": "protocol.initialize.request", "id": "i",
        "payload": {"protocol_versions": ["0.2"], "profiles": ["oxap.agent-control-core"]}});
    writeln!(serving.0.stdin.as_mut().unwrap(), "{initialize}").unwrap();
    let mut line = String::new();
    let output = serving.0.stdout.take().unwrap();
    BufReader::new(output).read_line(&mut line).unwrap();
    let answer: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(answer["type"], "protocol.initialize.response", "{answer}");
}

struct Serving(Child);

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn first_line(home: &Path, config: &Value, asked: &Value) -> (Serving, String) {
    let mut command = server(home, config, &[]);
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut serving = Serving(command.spawn().unwrap());
    writeln!(serving.0.stdin.as_mut().unwrap(), "{asked}").unwrap();
    let mut line = String::new();
    let output = serving.0.stdout.take().unwrap();
    BufReader::new(output).read_line(&mut line).unwrap();
    (serving, line)
}

#[test]
fn each_agent_binding_serves_the_documents_adapters() {
    let adapters = json!({"one": {"type": "memory"}, "two": {"type": "memory"}});
    let home = tempfile::tempdir().unwrap();
    let initialize = json!({"protocol": "oxap", "version": "0.2",
        "profile": "oxap.agent-control-core", "type": "protocol.initialize.request", "id": "i",
        "payload": {"protocol_versions": ["0.2"], "profiles": ["oxap.agent-control-core"]}});
    let raw = json!({"agent": {"stdio": "raw", "adapter": "two", "adapters": adapters}});
    let (_raw, line) = first_line(home.path(), &raw, &initialize);
    let answer: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(answer["type"], "protocol.initialize.response", "{answer}");
    assert!(!home.path().join(".oxap").exists());

    let multi = json!({"agent": {"stdio": "multi_session", "park_after": 0, "adapters": adapters}});
    let (_multi, line) = first_line(home.path(), &multi, &json!({"id": 1, "op": "adapters"}));
    assert!(
        line.contains("\"one\"") && line.contains("\"two\""),
        "{line}"
    );
    assert!(home.path().join(".oxap/sessions.jsonl").exists());
    let second = server(home.path(), &multi, &[]).output().unwrap();
    assert_eq!(second.status.code(), Some(1));
    let said = String::from_utf8(second.stderr).unwrap();
    assert!(said.contains("another hub is using"), "{said}");

    let http =
        json!({"agent": {"http": "localhost:0", "session_history": "", "adapters": adapters}});
    let (_http, line) = first_line(home.path(), &http, &json!({}));
    assert!(line.starts_with("listening on http://127.0.0.1:"), "{line}");
}

#[test]
fn an_oxap_entry_needs_a_service_document_and_a_listed_model() {
    let registry = json!({"adapters": {"oxap": {"model": "a/b@c"}}});
    assert!(refused(&registry, &["--stdio"], 1).contains("service document"));
    let config = json!({"agent": {"stdio": "multi_session", "session_history": "h",
                                  "adapters": {"oxap": {"model": "nobody/openai-completions@none"}}}});
    assert!(refused(&config, &[], 1).contains("does not list"));
}

fn opened_on(home: &Path, saved: Option<Value>) -> Vec<Value> {
    if let Some(saved) = saved {
        std::fs::create_dir(home.join(".oxap")).unwrap();
        std::fs::write(home.join(".oxap/config.json"), saved.to_string()).unwrap();
    }
    let (base, _seen) = peers();
    let config = json!({"agent": {
        "stdio": "multi_session",
        "adapters": {
            "saved": {"type": "oxap"},
            "named": {"type": "oxap", "model": "openai/openai-completions@fixture"},
        },
    }});
    let mut command = server(home, &config, &[]);
    command
        .env("OPENAI_API_KEY", "fixture")
        .env("OPENAI_BASE_URL", &base);
    let mut served = Served::start(command);
    ["saved", "named"]
        .iter()
        .map(|adapter| {
            let opening = envelope("session.open.request", json!({"session_id": adapter}));
            served.ask("open", json!({"adapter": adapter, "request": opening}));
            let opted = json!({"session_id": adapter, "allow_degraded_features": ["models.list"]});
            served.ask("models", opted)["payload"]["current_model_id"].clone()
        })
        .collect()
}

#[test]
fn a_served_native_session_with_no_model_opens_on_the_saved_default_under_the_one_its_entry_names()
{
    let home = tempfile::tempdir().unwrap();
    let saved = json!({"model": "other", "provider": "openai", "api": "openai-completions"});
    assert_eq!(
        opened_on(home.path(), Some(saved)),
        [
            "openai/openai-completions@other",
            "openai/openai-completions@fixture"
        ]
    );

    let home = tempfile::tempdir().unwrap();
    let moved = json!({"model": "other", "provider": "openai", "api": "openai-responses"});
    assert_eq!(
        opened_on(home.path(), Some(moved))[0],
        "openai/openai-completions@other"
    );

    for saved in [None, Some(json!({"model": "gone", "provider": "openai"}))] {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            opened_on(home.path(), saved)[0],
            "openai/openai-completions@fixture"
        );
    }
}

fn peers() -> (String, Receiver<(String, Value)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (sender, seen) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut head, mut line) = (String::new(), String::new());
            while reader.read_line(&mut line).unwrap() > 2 {
                head.push_str(&line);
                line.clear();
            }
            let length = head.lines().find_map(|line| {
                let (name, value) = line.split_once(": ")?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.parse().unwrap())
            });
            let mut body = vec![0; length.unwrap_or(0)];
            reader.read_exact(&mut body).unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap_or_default();
            let asked = head.split(" HTTP").next().unwrap().to_owned();
            let (kind, reply) = match asked.as_str() {
                "GET /v1/models" => (
                    "application/json",
                    json!({"data": [{"id": "fixture"}, {"id": "other"}]}).to_string(),
                ),
                "POST /v1/chat/completions" => ("text/event-stream", turn(&body)),
                _ => ("application/json", mcp(&body).to_string()),
            };
            sender.send((asked, body)).unwrap();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\nconnection: close\r\n\
                 mcp-session-id: peer-session\r\ncontent-length: {}\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
    });
    (base, seen)
}

fn mcp(message: &Value) -> Value {
    let result = match message["method"].as_str() {
        Some("initialize") => json!({"protocolVersion": "2025-03-26", "capabilities": {}}),
        Some("tools/list") => json!({"tools": [{"name": "echo"}]}),
        _ => json!({"content": [{"type": "text", "text": message["params"]["arguments"]["text"]}]}),
    };
    json!({"jsonrpc": "2.0", "id": message["id"], "result": result})
}

fn turn(request: &Value) -> String {
    let mut said = request["messages"].as_array().unwrap().iter();
    let call = |index: usize, name: &str, text: &str| {
        json!({"index": index, "id": format!("call-{index}"), "type": "function",
               "function": {"name": name, "arguments": json!({"text": text}).to_string()}})
    };
    let asked = request["messages"].to_string();
    let answered = said.any(|message| message["role"] == "tool");
    let results = request["messages"].as_array().unwrap().iter();
    let results: Vec<_> = results
        .filter(|message| message["role"] == "tool")
        .collect();
    let root = request["messages"][0]["content"]
        .as_str()
        .unwrap_or_default();
    let root = root
        .lines()
        .find_map(|line| line.strip_prefix("Default workspace root: "));
    let (delta, reason) = if asked.contains("wake shell") && results.len() == 1 {
        let started = results[0]["content"].as_str().unwrap_or_default();
        let path = started.split(" go to ").nth(1).unwrap_or_default();
        let path = path.split(". Read").next().unwrap_or_default();
        let arguments = json!({"workspace_root": root, "path": path, "wake_on": "READY"});
        let call = json!({"index": 0, "id": "call-job", "type": "function",
                          "function": {"name": "ShellJob", "arguments": arguments.to_string()}});
        (json!({"tool_calls": [call]}), "tool_calls")
    } else if asked.contains("shell") && !answered {
        let command = match asked.contains("wake shell") {
            true => "echo $$ > child; while [ ! -e go ]; do sleep 0.05; done; echo READY; sleep 30",
            false => "sleep 30 & echo $! > started; mv started child; wait",
        };
        let background = asked.contains("background shell") || asked.contains("wake shell");
        let arguments = json!({"workspace_root": root, "command": command,
                               "run_in_background": background});
        let call = json!({"index": 0, "id": "call-shell", "type": "function",
                          "function": {"name": "Shell", "arguments": arguments.to_string()}});
        (json!({"tool_calls": [call]}), "tool_calls")
    } else if answered || asked.contains("remember") || asked.contains("was compacted") {
        (json!({"content": "done"}), "stop")
    } else if request["tools"].to_string().contains("lookup") {
        (
            json!({"tool_calls": [call(0, "lookup", "oxap")]}),
            "tool_calls",
        )
    } else {
        let calls = [
            call(0, "mcp_local_echo", "one"),
            call(1, "mcp_remote_echo", "two"),
            call(2, "missing", "three"),
        ];
        (json!({"tool_calls": calls}), "tool_calls")
    };
    let delta = json!({"choices": [{"delta": delta}]});
    let stop = json!({"choices": [{"delta": {}, "finish_reason": reason}]});
    format!("data: {delta}\n\ndata: {stop}\n\ndata: [DONE]\n\n")
}

struct Served {
    child: Child,
    input: ChildStdin,
    lines: Receiver<Value>,
    asked: u64,
}

impl Served {
    fn start(mut command: Command) -> Self {
        let command = command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let (sender, lines) = channel();
        let output = BufReader::new(child.stdout.take().unwrap());
        std::thread::spawn(move || {
            for line in output.lines() {
                let _ = sender.send(serde_json::from_str(&line.unwrap()).unwrap());
            }
        });
        let input = child.stdin.take().unwrap();
        Self {
            child,
            input,
            lines,
            asked: 0,
        }
    }

    fn until(&self, wanted: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut seen = Vec::new();
        while !seen.last().is_some_and(&wanted) {
            let line = self.lines.recv_timeout(WAIT);
            seen.push(line.unwrap_or_else(|err| panic!("{err} after {seen:?}")));
        }
        seen
    }

    fn send(&mut self, op: &str, mut request: Value) {
        self.asked += 1;
        request["id"] = json!(self.asked);
        request["op"] = json!(op);
        writeln!(self.input, "{request}").unwrap();
    }

    fn ask(&mut self, op: &str, request: Value) -> Value {
        self.send(op, request);
        let seen = self.until(|line| line["id"] == self.asked && line.get("ok").is_some());
        let answer = seen.last().unwrap();
        assert_eq!(answer["ok"], true, "{answer}");
        answer["result"].clone()
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn envelope(kind: &str, payload: Value) -> Value {
    json!({"protocol": "oxap", "version": "0.2", "profile": "oxap.agent-control-core",
           "type": kind, "id": kind, "session_id": "s", "payload": payload})
}

fn alive(pid: &str) -> bool {
    let asked = Command::new("kill").args(["-0", pid]).output().unwrap();
    asked.status.success()
}

#[test]
fn a_served_native_session_calls_a_process_and_an_http_source_and_closes_both() {
    let home = tempfile::tempdir().unwrap();
    let (base, seen) = peers();
    let pid = home.path().join("pid");
    let config = json!({"agent": {
        "stdio": "multi_session",
        "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}},
        "tool_sources": {
            "local": {"kind": "process", "protocol": "mcp", "command": "/usr/bin/env",
                      "args": ["python3", "-u", "-c", PEER, pid],
                      "environment": ["PATH", "GREETING=hi"]},
            "remote": {"kind": "remote", "protocol": "mcp", "endpoint": format!("{base}/mcp")},
        },
    }});
    let mut command = server(home.path(), &config, &[]);
    command
        .env("OPENAI_API_KEY", "fixture")
        .env("OPENAI_BASE_URL", &base);
    let mut served = Served::start(command);
    let sources = json!([{"id": "local", "kind": "process"}, {"id": "remote", "kind": "remote"}]);
    let opening = envelope(
        "session.open.request",
        json!({"session_id": "s", "tool_sources": sources}),
    );
    served.ask("open", json!({"adapter": "native", "request": opening}));
    let listed = served.ask("tools", json!({"session_id": "s"}));
    for (name, source) in [
        ("Shell", "oxap"),
        ("mcp_local_echo", "local"),
        ("mcp_remote_echo", "remote"),
    ] {
        let mut tools = listed["payload"]["tools"].as_array().unwrap().iter();
        let held = tools.any(|tool| tool["name"] == name && tool["source"] == source);
        assert!(held, "{name} from {source}: {listed}");
    }

    served.ask("events", json!({"session_id": "s"}));
    let message = json!({"role": "user", "content": [{"type": "text", "text": "go"}]});
    let submit = envelope(
        "session.message.submit.request",
        json!({"session_id": "s", "delivery": "auto", "messages": [message]}),
    );
    served.send("submit", json!({"session_id": "s", "request": submit}));
    let events = served.until(|line| line["envelope"]["type"] == "run.completed");
    let events = events.iter().map(|line| &line["envelope"]);
    let ended = events.filter(|event| event["type"] == "action.call.completed");
    let sources: Vec<_> = ended.map(|event| &event["payload"]["source"]).collect();
    assert_eq!(sources, ["local", "remote"]);

    let process = std::fs::read_to_string(&pid).unwrap();
    assert!(alive(&process));
    let before: Vec<_> = seen.try_iter().collect();
    assert!(before.iter().all(|(asked, _)| asked != "DELETE /mcp"));
    let mut turns = before.iter();
    let told = turns.rfind(|(asked, _)| asked == "POST /v1/chat/completions");
    let told = told.unwrap().1["messages"].to_string();
    for result in ["hi one", "two", "Tool execution failed: ToolNotFound"] {
        assert!(told.contains(result), "{result}: {told}");
    }

    served.ask("close", json!({"session_id": "s"}));
    let (asked, _) = seen.recv_timeout(WAIT).unwrap();
    assert_eq!(asked, "DELETE /mcp");
    let deadline = Instant::now() + WAIT;
    while alive(&process) {
        assert!(
            Instant::now() < deadline,
            "the process outlived its session"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn shelled(home: &Path, text: &str) -> (Served, Receiver<(String, Value)>) {
    let (base, seen) = peers();
    let config = json!({"agent": {
        "stdio": "multi_session",
        "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}},
    }});
    let mut command = server(home, &config, &[]);
    command
        .env("OPENAI_API_KEY", "fixture")
        .env("OPENAI_BASE_URL", &base);
    let mut served = Served::start(command);
    let metadata = json!({"oxap": {"permission_mode": "bypass"}});
    let opening = envelope(
        "session.open.request",
        json!({"session_id": "s", "metadata": metadata}),
    );
    served.ask("open", json!({"adapter": "native", "request": opening}));
    served.ask("events", json!({"session_id": "s"}));
    let message = json!({"role": "user", "content": [{"type": "text", "text": text}]});
    let submit = envelope(
        "session.message.submit.request",
        json!({"session_id": "s", "delivery": "auto", "messages": [message]}),
    );
    served.send("submit", json!({"session_id": "s", "request": submit}));
    (served, seen)
}

fn started_child(home: &Path) -> String {
    let child = home.join("child");
    let deadline = Instant::now() + WAIT;
    while !child.exists() {
        assert!(Instant::now() < deadline, "the command never started");
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::read_to_string(&child).unwrap().trim().to_owned()
}

#[test]
fn cancelling_a_served_native_run_stops_its_shell_command_and_what_it_started() {
    let home = tempfile::tempdir().unwrap();
    let (mut served, _seen) = shelled(home.path(), "shell");
    let began = served.until(|line| line["envelope"]["type"] == "action.call.started");
    let run = began.last().unwrap()["envelope"]["run_id"].clone();
    let pid = started_child(home.path());
    let mut cancel = envelope(
        "run.cancel.request",
        json!({"session_id": "s", "run_id": run}),
    );
    cancel["run_id"] = run;
    let asked = Instant::now();
    served.send("cancel", json!({"session_id": "s", "request": cancel}));
    served.until(|line| line["envelope"]["type"] == "run.cancelled");
    assert!(asked.elapsed() < Duration::from_secs(10));
    let deadline = Instant::now() + WAIT;
    while alive(&pid) {
        assert!(Instant::now() < deadline, "the command outlived its run");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_served_native_session_keeps_a_background_shell_job_past_its_run_and_ends_it_at_close() {
    let home = tempfile::tempdir().unwrap();
    let (mut served, _seen) = shelled(home.path(), "background shell");
    let ran = served.until(|line| line["envelope"]["type"] == "run.completed");
    let pid = started_child(home.path());
    let answer = ran.iter().map(|line| line.to_string()).collect::<String>();
    assert!(answer.contains("started background job "), "{answer}");
    assert!(alive(&pid), "the job ended with its run");
    served.send("close", json!({"session_id": "s"}));
    let closing = served.until(|line| line["event"] == "oxap-session-closed");
    let ended = closing
        .iter()
        .find(|line| line["envelope"]["type"] == "session.task.ended");
    let ended = &ended.expect("no task ending before the close")["envelope"]["payload"];
    assert_eq!(ended["status"], "cancelled", "{ended}");
    assert_eq!(ended["cause"], "session_closed", "{ended}");
    let deadline = Instant::now() + WAIT;
    while alive(&pid) {
        assert!(Instant::now() < deadline, "the job outlived its session");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_served_native_session_reads_and_cancels_a_background_job_the_host_names() {
    let home = tempfile::tempdir().unwrap();
    let (mut served, _seen) = shelled(home.path(), "background shell");
    let ran = served.until(|line| line["envelope"]["type"] == "run.completed");
    let pid = started_child(home.path());
    let answer = ran.iter().map(|line| line.to_string()).collect::<String>();
    let task = answer.split("started background job ").nth(1).unwrap();
    let task = task.split(';').next().unwrap();
    let asked = json!({"session_id": "s", "task_id": task});
    let output = envelope("session.task.output.request", asked.clone());
    let read = served.ask("task_output", json!({"session_id": "s", "request": output}));
    assert_eq!(read["type"], "session.task.output.response", "{read}");
    assert_eq!(read["payload"]["ended"], false, "{read}");
    let cancel = envelope("session.task.cancel.request", asked);
    let cancelled = served.ask("cancel", json!({"session_id": "s", "request": cancel}));
    assert_eq!(cancelled["payload"]["outcome"], "requested", "{cancelled}");
    let deadline = Instant::now() + WAIT;
    while alive(&pid) {
        assert!(Instant::now() < deadline, "the cancelled job kept running");
        std::thread::sleep(Duration::from_millis(10));
    }
    let unknown = json!({"session_id": "s", "task_id": "job-9-000000000000"});
    for (op, kind) in [("task_output", "output"), ("cancel", "cancel")] {
        let asked = envelope(&format!("session.task.{kind}.request"), unknown.clone());
        served.send(op, json!({"session_id": "s", "request": asked}));
        let seen = served.until(|line| line["id"] == served.asked && line.get("ok").is_some());
        let refused = seen.last().unwrap();
        assert_eq!(refused["error"]["code"], "invalid_submission", "{refused}");
    }
}

#[test]
fn a_served_native_session_refuses_a_misnamed_provided_tool_and_waits_on_one_it_admits() {
    let home = tempfile::tempdir().unwrap();
    let (base, seen) = peers();
    let config = json!({"agent": {
        "stdio": "multi_session",
        "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}},
    }});
    let mut command = server(home.path(), &config, &[]);
    command
        .env("OPENAI_API_KEY", "fixture")
        .env("OPENAI_BASE_URL", &base);
    let mut served = Served::start(command);
    let lookup = json!({"name": "lookup", "description": "Look a word up.",
                        "input_schema": {"type": "object"}, "execution_owner": "user",
                        "source": "oxap"});
    let mut spaced = lookup.clone();
    spaced["name"] = json!("look up");
    let refusing = envelope(
        "session.open.request",
        json!({"session_id": "s", "tools": [spaced]}),
    );
    served.send("open", json!({"adapter": "native", "request": refusing}));
    let answered = served.until(|line| line["id"] == served.asked && line.get("ok").is_some());
    let refused = answered.last().unwrap();
    assert_eq!(refused["error"]["code"], "unsupported_feature", "{refused}");
    assert_eq!(refused["error"]["details"]["tool"], "look up", "{refused}");
    let opening = json!({"session_id": "s", "tools": [lookup]});
    let opening = envelope("session.open.request", opening);
    served.ask("open", json!({"adapter": "native", "request": opening}));
    let listed = served.ask("tools", json!({"session_id": "s"}));
    let mut tools = listed["payload"]["tools"].as_array().unwrap().iter();
    let provided = tools.find(|tool| tool["name"] == "lookup").unwrap();
    assert_eq!(provided["execution_owner"], "user", "{listed}");

    served.ask("events", json!({"session_id": "s"}));
    let message = json!({"role": "user", "content": [{"type": "text", "text": "go"}]});
    let asked = json!({"session_id": "s", "delivery": "auto", "messages": [message]});
    let submit = envelope("session.message.submit.request", asked);
    served.send("submit", json!({"session_id": "s", "request": submit}));
    let events = served.until(|line| line["envelope"]["type"] == "action.call.requested");
    let call = events.last().unwrap()["envelope"]["payload"].clone();
    assert_eq!(call["execution_owner"], "user", "{call}");
    let fields = [
        "interaction_id",
        "session_id",
        "run_id",
        "tool_call_id",
        "requested_by",
        "responded_by",
    ];
    let mut resolution = json!({"result": {"meaning": "oxap"}});
    for field in fields {
        resolution[field] = call[field].clone();
    }
    let mut resolution = envelope("action.call.resolve.request", resolution);
    resolution["run_id"] = call["run_id"].clone();
    resolution["capability_revision"] = json!(oxap_adapter_oxap::CAPABILITY_REVISION);
    served.send("resolve", json!({"session_id": "s", "request": resolution}));
    let asked = served.asked;
    let mut events = Vec::new();
    let answer = |seen: &[Value]| {
        let mut seen = seen.iter();
        seen.find(|line| line["id"] == asked && line.get("ok").is_some())
            .cloned()
    };
    let settled = |seen: &[Value]| {
        let mut seen = seen.iter();
        seen.any(|line| line["envelope"]["type"] == "run.completed")
    };
    while answer(&events).is_none() || !settled(&events) {
        events.extend(served.until(|_| true));
    }
    let answered = answer(&events).unwrap();
    assert_eq!(
        answered["result"]["payload"]["accepted"], true,
        "{answered}"
    );
    let completed = events
        .iter()
        .find(|line| line["envelope"]["type"] == "action.call.completed")
        .expect("the call completes");
    let result = &completed["envelope"]["payload"]["result"];
    assert_eq!(*result, json!({"meaning": "oxap"}));
    let turns = seen
        .try_iter()
        .filter(|(asked, _)| asked == "POST /v1/chat/completions");
    let last = turns.last().unwrap().1;
    let told = last["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(told["role"], "tool", "{told}");
    assert_eq!(told["content"], r#"{"meaning":"oxap"}"#, "{told}");
}

#[test]
fn a_served_native_session_starts_a_run_when_a_background_job_matches_its_wake_rule() {
    let home = tempfile::tempdir().unwrap();
    let (mut served, seen) = shelled(home.path(), "wake shell");
    let ran = served.until(|line| line["envelope"]["type"] == "run.completed");
    let first = ran.last().unwrap()["envelope"]["run_id"].clone();
    let answer = ran.iter().map(|line| line.to_string()).collect::<String>();
    let task = answer.split("started background job ").nth(1).unwrap();
    let task = task.split(';').next().unwrap();
    let pid = started_child(home.path());
    std::fs::write(home.path().join("go"), "").unwrap();
    let deadline = Instant::now() + WAIT;
    let woken = loop {
        let state = served.ask("state", json!({"session_id": "s"}))["payload"].clone();
        let settled = state["as_of"]["settled"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let runs = settled.iter().map(|run| &run["run_id"]);
        if let Some(run) = runs
            .chain([&state["active_run_id"]])
            .find(|run| run.is_string() && **run != first)
        {
            break run.clone();
        }
        assert!(Instant::now() < deadline, "no run started");
        std::thread::sleep(Duration::from_millis(10));
    };
    served.send(
        "events",
        json!({"session_id": "s", "run_id": woken, "after": 0}),
    );
    let events = served.until(|line| line["envelope"]["type"] == "run.completed");
    let started = events
        .iter()
        .find(|line| line["envelope"]["type"] == "run.started");
    let trigger = &started.unwrap()["envelope"]["payload"]["trigger"];
    assert_eq!(
        trigger,
        &json!({"kind": "background_task", "task_id": task})
    );
    let told = seen
        .try_iter()
        .filter(|(asked, _)| asked == "POST /v1/chat/completions");
    let told = told.last().unwrap().1["messages"].to_string();
    assert!(told.contains("Matching line: READY"), "{told}");
    assert!(alive(&pid), "the job ended when its rule matched");
}

#[test]
fn a_served_native_session_reports_a_background_job_as_a_session_task_until_it_ends() {
    let home = tempfile::tempdir().unwrap();
    let (mut served, _seen) = shelled(home.path(), "background shell");
    let ran = served.until(|line| line["envelope"]["type"] == "run.completed");
    let run = &ran.last().unwrap()["envelope"]["run_id"];
    let line = ran
        .iter()
        .find(|line| line["envelope"]["type"] == "session.task.started");
    let line = line.expect("no session.task.started before the run ended");
    assert_eq!(line.get("sequence"), None, "{line}");
    let started = &line["envelope"];
    assert_eq!(started["session_id"], "s", "{started}");
    assert_eq!(started.get("run_id"), None, "{started}");
    assert_eq!(started["sequence"], 1, "{started}");
    let revision = &ran.last().unwrap()["envelope"]["capability_revision"];
    assert!(revision.is_string(), "{revision}");
    assert_eq!(&started["capability_revision"], revision, "{started}");
    let task = &started["payload"]["task"];
    for (member, value) in [
        ("kind", json!("command")),
        ("status", json!("running")),
        ("run_id", run.clone()),
        ("tool_call_id", json!("call-shell")),
        ("cancellable", json!(true)),
    ] {
        assert_eq!(task[member], value, "{member}: {task}");
    }
    let state = served.ask("state", json!({"session_id": "s"}));
    assert_eq!(state["payload"]["tasks"], json!([task]), "{state}");

    let asked = json!({"session_id": "s", "task_id": task["task_id"]});
    let cancel = envelope("session.task.cancel.request", asked);
    served.send("cancel", json!({"session_id": "s", "request": cancel}));
    let answered = |line: &Value| line["id"] == served.asked && line.get("ok").is_some();
    let ends = |line: &Value| line["envelope"]["type"] == "session.task.ended";
    let mut seen = served.until(|line| answered(line) || ends(line));
    let waiting: &dyn Fn(&Value) -> bool = match ends(seen.last().unwrap()) {
        true => &answered,
        false => &ends,
    };
    seen.extend(served.until(waiting));
    let answer = seen.iter().find(|line| answered(line)).unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    let ended = &seen.iter().find(|line| ends(line)).unwrap()["envelope"];
    assert_eq!(ended["sequence"], 2, "{ended}");
    assert_eq!(&ended["capability_revision"], revision, "{ended}");
    let wanted = json!({"task_id": task["task_id"], "status": "cancelled",
                        "cause": "cancelled_by_host"});
    assert_eq!(ended["payload"], wanted, "{ended}");
    let state = served.ask("state", json!({"session_id": "s"}));
    let listed = &state["payload"]["tasks"][0];
    assert_eq!(listed["status"], "cancelled", "{state}");
    assert_eq!(listed["cause"], "cancelled_by_host", "{state}");
}

fn posted(address: &str, path: &str, body: &Value) {
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    let body = body.to_string();
    let length = body.len();
    let head = format!("POST {path} HTTP/1.1\r\nHost: {address}\r\nContent-Length: {length}");
    write!(
        stream,
        "{head}\r\nContent-Type: application/json\r\n\r\n{body}"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

#[test]
fn a_served_native_session_sends_its_task_events_over_http_without_an_event_id() {
    let home = tempfile::tempdir().unwrap();
    let (base, _seen) = peers();
    let adapters =
        json!({"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}});
    let config =
        json!({"agent": {"http": "localhost:0", "session_history": "", "adapters": adapters}});
    let mut command = server(home.path(), &config, &[]);
    command
        .env("OPENAI_API_KEY", "fixture")
        .env("OPENAI_BASE_URL", &base)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut serving = Serving(command.spawn().unwrap());
    let mut line = String::new();
    let output = serving.0.stdout.take().unwrap();
    BufReader::new(output).read_line(&mut line).unwrap();
    let address = line.trim().strip_prefix("listening on http://").unwrap();
    let metadata = json!({"oxap": {"permission_mode": "bypass"}});
    let opening = json!({"session_id": "s", "metadata": metadata});
    posted(
        address,
        "/adapters/native/sessions",
        &envelope("session.open.request", opening),
    );
    let mut events = std::net::TcpStream::connect(address).unwrap();
    events.set_read_timeout(Some(WAIT)).unwrap();
    write!(
        events,
        "GET /sessions/s/events HTTP/1.1\r\nHost: {address}\r\n\r\n"
    )
    .unwrap();
    let message =
        json!({"role": "user", "content": [{"type": "text", "text": "background shell"}]});
    let submit = json!({"session_id": "s", "delivery": "auto", "messages": [message]});
    posted(
        address,
        "/sessions/s/submit",
        &envelope("session.message.submit.request", submit),
    );
    let mut frame = Vec::new();
    for line in BufReader::new(events).lines() {
        let line = line.unwrap();
        if !line.is_empty() {
            frame.push(line);
            continue;
        }
        if frame
            .iter()
            .any(|line| line.contains("\"session.task.started\""))
        {
            assert!(
                frame.iter().all(|line| !line.starts_with("id:")),
                "{frame:?}"
            );
            return;
        }
        frame.clear();
    }
    panic!("the stream ended without session.task.started");
}

#[test]
fn a_served_native_session_lists_the_served_catalog_and_opens_on_the_model_it_names() {
    let home = tempfile::tempdir().unwrap();
    let (base, _seen) = peers();
    let config = json!({"agent": {
        "stdio": "multi_session",
        "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}},
    }});
    let mut command = server(home.path(), &config, &[]);
    command
        .env("OPENAI_API_KEY", "fixture")
        .env("OPENAI_BASE_URL", &base);
    let mut served = Served::start(command);
    let open = |id: &str, model: &str| {
        let metadata = json!({"oxap": {"model": model}});
        let opening = json!({"session_id": id, "metadata": metadata});
        let opening = envelope("session.open.request", opening);
        json!({"adapter": "native", "request": opening})
    };
    served.ask("open", open("s", "openai/openai-chat-completions@fixture"));
    let opted = json!({"session_id": "s", "allow_degraded_features": ["models.list"]});
    let listed = served.ask("models", opted)["payload"].clone();
    assert_eq!(
        listed["current_model_id"],
        "openai/openai-completions@fixture"
    );
    let models = listed["models"].as_array().unwrap();
    let defaults: Vec<_> = models
        .iter()
        .filter(|model| model["default"] == true)
        .collect();
    assert_eq!(defaults.len(), 1, "{listed}");
    assert_eq!(defaults[0]["id"], "openai/openai-completions@fixture");
    let named = models.iter().all(|model| model["display_name"].is_string());
    assert!(named, "{listed}");

    served.send("open", open("t", "openai/openai-completions@elsewhere"));
    let refused = served.until(|line| line["id"] == served.asked && line.get("ok").is_some());
    let refused = refused.last().unwrap();
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(refused.to_string().contains("elsewhere"), "{refused}");
}

#[test]
fn a_served_native_session_switches_its_model_and_runs_one_run_on_another() {
    let home = tempfile::tempdir().unwrap();
    let (base, seen) = peers();
    let config = json!({"agent": {
        "stdio": "multi_session",
        "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}},
    }});
    let mut command = server(home.path(), &config, &[]);
    command
        .env("OPENAI_API_KEY", "fixture")
        .env("OPENAI_BASE_URL", &base);
    let mut served = Served::start(command);
    let opening = envelope("session.open.request", json!({"session_id": "s"}));
    served.ask("open", json!({"adapter": "native", "request": opening}));

    let other = "openai/openai-completions@other";
    let switch = envelope(
        "session.model.switch.request",
        json!({"session_id": "s", "model_id": other}),
    );
    let switched = served.ask(
        "session.model.switch",
        json!({"session_id": "s", "request": switch}),
    );
    assert_eq!(switched["payload"]["model_id"], other, "{switched}");
    assert_eq!(
        switched["payload"]["previous_model_id"],
        "openai/openai-completions@fixture"
    );

    served.ask("events", json!({"session_id": "s"}));
    let mut sent_to = |model_id: Option<&str>| {
        let message = json!({"role": "user", "content": [{"type": "text", "text": "go"}]});
        let mut asked = json!({"session_id": "s", "delivery": "auto", "messages": [message]});
        if let Some(model_id) = model_id {
            asked["model_id"] = json!(model_id);
        }
        let submit = envelope("session.message.submit.request", asked);
        served.send("submit", json!({"session_id": "s", "request": submit}));
        let events = served.until(|line| line["envelope"]["type"] == "run.completed");
        let completed = &events.last().unwrap()["envelope"]["payload"];
        let turns = seen
            .try_iter()
            .filter(|(asked, _)| asked == "POST /v1/chat/completions");
        let models: Vec<_> = turns.map(|(_, body)| body["model"].clone()).collect();
        (completed["model_id"].clone(), models)
    };
    let (named, models) = sent_to(Some("openai/openai-completions@fixture"));
    assert_eq!(named, "openai/openai-completions@fixture");
    assert!(
        !models.is_empty() && models.iter().all(|model| model == "fixture"),
        "{models:?}"
    );
    let (named, models) = sent_to(None);
    assert_eq!(named, other);
    assert!(
        !models.is_empty() && models.iter().all(|model| model == "other"),
        "{models:?}"
    );
}

#[test]
fn a_served_native_session_opens_with_a_reasoning_level_and_output_limit_and_changes_both_live() {
    let home = tempfile::tempdir().unwrap();
    let (base, seen) = peers();
    let config = json!({"agent": {
        "stdio": "multi_session",
        "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}},
    }});
    let mut command = server(home.path(), &config, &[]);
    command
        .env("OPENAI_API_KEY", "fixture")
        .env("OPENAI_BASE_URL", &base);
    let mut served = Served::start(command);
    let opening = envelope(
        "session.open.request",
        json!({"session_id": "s", "reasoning_level": "high", "metadata": {"oxap": {"output": 4000}}}),
    );
    let opened = served.ask("open", json!({"adapter": "native", "request": opening}));
    assert_eq!(opened["payload"]["reasoning_level"], "high", "{opened}");
    served.ask("events", json!({"session_id": "s"}));
    assert_eq!(
        output_limits_of_a_run(&mut served, &seen, "submit-1"),
        [4000]
    );

    let mut update = envelope(
        "session.settings.update.request",
        json!({"session_id": "s", "reasoning_level": "max"}),
    );
    update["extensions"] = json!({"oxap": {"output": 3000}});
    let updated = served.ask("settings", json!({"session_id": "s", "request": update}));
    assert_eq!(updated["payload"]["reasoning_level"], "max", "{updated}");
    assert_eq!(updated["payload"]["previous_reasoning_level"], "high");
    assert_eq!(
        output_limits_of_a_run(&mut served, &seen, "submit-2"),
        [3000]
    );
}

fn output_limits_of_a_run(
    served: &mut Served,
    seen: &Receiver<(String, Value)>,
    id: &str,
) -> Vec<Value> {
    let message = json!({"role": "user", "content": [{"type": "text", "text": "go"}]});
    let asked = json!({"session_id": "s", "delivery": "auto", "messages": [message]});
    let mut submit = envelope("session.message.submit.request", asked);
    submit["id"] = json!(id);
    served.send("submit", json!({"session_id": "s", "request": submit}));
    served.until(|line| line["envelope"]["type"] == "run.completed");
    let turns = seen
        .try_iter()
        .filter(|(asked, _)| asked == "POST /v1/chat/completions");
    let mut limits: Vec<_> = turns.map(|(_, body)| body["max_tokens"].clone()).collect();
    limits.dedup();
    limits
}

#[test]
fn a_served_native_session_opened_with_a_token_threshold_compacts_between_turns() {
    let home = tempfile::tempdir().unwrap();
    let (base, _seen) = peers();
    let config = json!({"agent": {
        "stdio": "multi_session",
        "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}},
    }});
    let mut command = server(home.path(), &config, &[]);
    command
        .env("OPENAI_API_KEY", "fixture")
        .env("OPENAI_BASE_URL", &base);
    let mut served = Served::start(command);
    let policy = json!({"kind": "tokens", "tokens": 1});
    let opening = envelope(
        "session.open.request",
        json!({"session_id": "s", "compaction_policy": policy}),
    );
    let opened = served.ask("open", json!({"adapter": "native", "request": opening}));
    assert_eq!(opened["payload"]["compaction_policy"], policy, "{opened}");

    served.ask("events", json!({"session_id": "s"}));
    let message = json!({"role": "user", "content": [{"type": "text", "text": "go"}]});
    let asked = json!({"session_id": "s", "delivery": "auto", "messages": [message]});
    let submit = envelope("session.message.submit.request", asked);
    served.send("submit", json!({"session_id": "s", "request": submit}));
    let seen = served.until(|line| line["envelope"]["type"] == "run.completed");
    let kinds: Vec<_> = seen.iter().map(|line| &line["envelope"]["type"]).collect();
    let started = kinds
        .iter()
        .position(|kind| *kind == "run.compaction.started");
    let started = started.unwrap_or_else(|| panic!("{kinds:?}"));
    assert_eq!(kinds[started + 1], "run.compaction.ended", "{kinds:?}");
    let ended = &seen[started + 1]["envelope"]["payload"];
    assert_eq!(ended["outcome"], "completed", "{ended}");
    assert_eq!(ended["summary"]["content"], "done", "{ended}");
}

#[test]
fn a_served_native_session_compacts_on_request_in_a_run_of_its_own() {
    let home = tempfile::tempdir().unwrap();
    let (base, _seen) = peers();
    let config = json!({"agent": {
        "stdio": "multi_session",
        "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}},
    }});
    let mut command = server(home.path(), &config, &[]);
    command
        .env("OPENAI_API_KEY", "fixture")
        .env("OPENAI_BASE_URL", &base);
    let mut served = Served::start(command);
    let opening = envelope("session.open.request", json!({"session_id": "s"}));
    served.ask("open", json!({"adapter": "native", "request": opening}));
    served.ask("events", json!({"session_id": "s"}));
    let message = json!({"role": "user", "content": [{"type": "text", "text": "go"}]});
    let asked = json!({"session_id": "s", "delivery": "auto", "messages": [message]});
    let submit = envelope("session.message.submit.request", asked);
    served.send("submit", json!({"session_id": "s", "request": submit}));
    served.until(|line| line["envelope"]["type"] == "run.completed");

    let compact = envelope("session.compact.request", json!({"session_id": "s"}));
    served.send("submit", json!({"session_id": "s", "request": compact}));
    let seen = served.until(|line| line["envelope"]["type"] == "run.completed");
    let kinds: Vec<_> = seen.iter().map(|line| &line["envelope"]["type"]).collect();
    let started = kinds
        .iter()
        .position(|kind| *kind == "run.compaction.started");
    let started = started.unwrap_or_else(|| panic!("{kinds:?}"));
    assert_eq!(seen[started]["envelope"]["payload"]["reason"], "requested");
    let completed = &seen.last().unwrap()["envelope"]["payload"];
    assert_eq!(completed["stop_reason"], "compacted", "{completed}");
    assert_eq!(
        completed["final_response"]["content"], "done",
        "{completed}"
    );
}

#[test]
fn a_served_native_session_is_saved_and_reopens_on_a_restarted_server() {
    let home = tempfile::tempdir().unwrap();
    let (base, seen) = peers();
    let config = json!({"agent": {
        "stdio": "multi_session",
        "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}},
    }});
    let start = |opening: Value| {
        let mut command = server(home.path(), &config, &[]);
        command
            .env("OPENAI_API_KEY", "fixture")
            .env("OPENAI_BASE_URL", &base);
        let mut served = Served::start(command);
        let opening = envelope("session.open.request", opening);
        served.ask("open", json!({"adapter": "native", "request": opening}));
        served.ask("events", json!({"session_id": "s"}));
        served
    };
    let prompt = |served: &mut Served, text: &str| {
        let message = json!({"role": "user", "content": [{"type": "text", "text": text}]});
        let asked = json!({"session_id": "s", "delivery": "auto", "messages": [message]});
        let submit = envelope("session.message.submit.request", asked);
        served.send("submit", json!({"session_id": "s", "request": submit}));
        served.until(|line| line["envelope"]["type"] == "run.completed");
    };
    let mut served = start(json!({"session_id": "s"}));
    prompt(&mut served, "remember the first");
    served.ask("close", json!({"session_id": "s"}));
    drop(served);
    let saved = std::fs::read_to_string(home.path().join(".oxap/sessions/s.jsonl")).unwrap();
    assert!(
        saved.contains(r#""type":"message_end","role":"user""#),
        "{saved}"
    );
    assert!(home.path().join(".oxap/sessions/s.meta.json").exists());

    let mut served = start(json!({"session_id": "s", "reopen": true}));
    prompt(&mut served, "remember the second");
    let asked = seen
        .try_iter()
        .filter(|(asked, _)| asked == "POST /v1/chat/completions");
    let told = asked.last().unwrap().1["messages"].to_string();
    let said = ["remember the first", "done", "remember the second"].map(|text| told.find(text));
    assert!(
        said.iter().all(Option::is_some) && said.is_sorted(),
        "{told}"
    );
}

#[test]
fn a_session_that_never_ran_reopens_on_a_restarted_server_under_the_settings_it_last_held() {
    let home = tempfile::tempdir().unwrap();
    let (base, _seen) = peers();
    let config = json!({"agent": {
        "stdio": "multi_session",
        "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}},
    }});
    let start = || {
        let mut command = server(home.path(), &config, &[]);
        command
            .env("OPENAI_API_KEY", "fixture")
            .env("OPENAI_BASE_URL", &base);
        Served::start(command)
    };
    let policy = json!({"kind": "tokens", "tokens": 1});
    let mut served = start();
    let opening = envelope(
        "session.open.request",
        json!({"session_id": "s", "reasoning_level": "high", "compaction_policy": policy}),
    );
    served.ask("open", json!({"adapter": "native", "request": opening}));
    let update = envelope(
        "session.settings.update.request",
        json!({"session_id": "s", "reasoning_level": "max"}),
    );
    served.ask("settings", json!({"session_id": "s", "request": update}));
    drop(served);

    let mut served = start();
    let reopening = envelope(
        "session.open.request",
        json!({"session_id": "s", "reopen": true}),
    );
    let reopened = served.ask("open", json!({"adapter": "native", "request": reopening}));
    assert_eq!(reopened["type"], "session.open.response", "{reopened}");
    let state = served.ask("state", json!({"session_id": "s"}));
    assert_eq!(state["payload"]["reasoning_level"], "max", "{state}");
    assert_eq!(state["payload"]["compaction_policy"], policy, "{state}");
}

#[test]
fn without_a_home_sessions_go_unsaved_unless_the_document_asks_for_saving() {
    let home = tempfile::tempdir().unwrap();
    for (save, code, said) in [
        (None, 0, "HOME is not set, so served sessions are not saved"),
        (
            Some(true),
            1,
            "cannot open the oxap session store: HOME is not set",
        ),
    ] {
        let mut config = json!({"agent": {"stdio": "multi_session", "adapters": {"memory": {}}}});
        if let Some(save) = save {
            config["agent"]["save_sessions"] = json!(save);
        }
        let mut command = server(home.path(), &config, &[]);
        let output = command.env_remove("HOME").output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(code), "{stderr}");
        assert!(stderr.contains(said), "{stderr}");
    }
}

#[test]
fn a_server_asked_to_save_sessions_exits_when_its_store_cannot_be_written() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".oxap")).unwrap();
    std::fs::write(home.path().join(".oxap/sessions"), "not a directory").unwrap();
    let config = json!({"agent": {"stdio": "multi_session", "save_sessions": true,
                                  "adapters": {"memory": {}}}});
    let output = server(home.path(), &config, &[]).output().unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("cannot open the oxap session store"),
        "{stderr}"
    );
}

#[test]
fn a_saved_session_id_that_names_no_file_is_refused_as_an_invalid_request() {
    let home = tempfile::tempdir().unwrap();
    let (base, _seen) = peers();
    let config = json!({"agent": {"stdio": "multi_session",
        "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}}}});
    let mut command = server(home.path(), &config, &[]);
    command
        .env("OPENAI_API_KEY", "fixture")
        .env("OPENAI_BASE_URL", &base);
    let mut served = Served::start(command);
    let opening = envelope("session.open.request", json!({"session_id": "a/b"}));
    served.send("open", json!({"adapter": "native", "request": opening}));
    let seen = served.until(|line| line["id"] == served.asked && line.get("ok").is_some());
    let refused = seen.last().unwrap();
    assert_eq!(refused["error"]["code"], "invalid_request", "{refused}");
}

#[test]
fn unnamed_sessions_saved_without_a_history_get_new_ids_after_a_restart() {
    let home = tempfile::tempdir().unwrap();
    let (base, _seen) = peers();
    let config = json!({"agent": {"stdio": "multi_session", "session_history": "",
        "adapters": {"native": {"type": "oxap", "model": "openai/openai-completions@fixture"}}}});
    let opened = || {
        let mut command = server(home.path(), &config, &[]);
        command
            .env("OPENAI_API_KEY", "fixture")
            .env("OPENAI_BASE_URL", &base);
        let mut served = Served::start(command);
        let opening = envelope("session.open.request", json!({}));
        let answer = served.ask("open", json!({"adapter": "native", "request": opening}));
        answer["session_id"].as_str().unwrap().to_owned()
    };
    let first = opened();
    assert_ne!(first, opened());
}

#[test]
fn a_server_that_cannot_lock_its_history_leaves_no_session_store_behind() {
    let home = tempfile::tempdir().unwrap();
    let holding = json!({"agent": {"stdio": "multi_session", "session_history": "h",
                                   "save_sessions": false, "adapters": {"memory": {}}}});
    let mut held = Served::start(server(home.path(), &holding, &[]));
    held.ask("adapters", json!({}));
    let saving = json!({"agent": {"stdio": "multi_session", "session_history": "h",
                                  "save_sessions": true, "adapters": {"memory": {}}}});
    let output = server(home.path(), &saving, &[]).output().unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("session history"), "{stderr}");
    assert!(!home.path().join(".oxap/sessions").exists());
}

fn provider() -> (String, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (sender, seen) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut head, mut line) = (String::new(), String::new());
            while reader.read_line(&mut line).unwrap() > 2 {
                head.push_str(&line.to_ascii_lowercase());
                line.clear();
            }
            let delta = json!({"choices": [{"delta": {"content": "done"}}]});
            let stop = json!({"choices": [{"delta": {}, "finish_reason": "stop"}]});
            let (kind, reply) = match head.starts_with("get /v1/models ") {
                true => {
                    let listed = json!({"data": [{"id": "local"}, {"id": "other"}]});
                    ("application/json", listed.to_string())
                }
                false => (
                    "text/event-stream",
                    format!("data: {delta}\n\ndata: {stop}\n\ndata: [DONE]\n\n"),
                ),
            };
            sender.send(head).unwrap();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\nconnection: close\r\n\
                 content-length: {}\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
        }
    });
    (base, seen)
}

fn custom_turn(provider: Value, environment: &[(&str, &str)]) -> (Vec<String>, Value, String) {
    let home = tempfile::tempdir().unwrap();
    let (base, seen) = self::provider();
    let mut provider = provider;
    provider["base_url"] = json!(format!("{base}/v1/"));
    if provider.get("models").is_none() {
        provider["models"] = json!([{"id": "local", "name": "Local Model"}]);
    }
    let file = json!({"providers": [provider]});
    let model = "gateway/openai-completions@local";
    provider_turn(home.path(), &file, &seen, model, environment)
}

fn provider_turn(
    home: &Path,
    file: &Value,
    seen: &Receiver<String>,
    model: &str,
    environment: &[(&str, &str)],
) -> (Vec<String>, Value, String) {
    std::fs::create_dir_all(home.join(".oxap")).unwrap();
    std::fs::write(home.join(".oxap/providers.json"), file.to_string()).unwrap();
    served_turn(home, seen, model, environment)
}

fn served_turn(
    home: &Path,
    seen: &Receiver<String>,
    model: &str,
    environment: &[(&str, &str)],
) -> (Vec<String>, Value, String) {
    let config = json!({"agent": {
        "stdio": "multi_session",
        "adapters": {"native": {"type": "oxap", "model": model}},
    }});
    let mut command = server(home, &config, &[]);
    command.envs(environment.iter().copied());
    let mut served = Served::start(command);
    let opening = envelope("session.open.request", json!({"session_id": "s"}));
    served.ask("open", json!({"adapter": "native", "request": opening}));
    let opted = json!({"session_id": "s", "allow_degraded_features": ["models.list"]});
    let listed = served.ask("models", opted)["payload"].clone();

    served.ask("events", json!({"session_id": "s"}));
    let message = json!({"role": "user", "content": [{"type": "text", "text": "go"}]});
    let submit = envelope(
        "session.message.submit.request",
        json!({"session_id": "s", "delivery": "auto", "messages": [message]}),
    );
    served.send("submit", json!({"session_id": "s", "request": submit}));
    let ended = ["run.completed", "run.failed"];
    let events = served.until(|line| ended.iter().any(|kind| line["envelope"]["type"] == *kind));
    let heads = seen.try_iter().collect();
    (heads, listed, serde_json::to_string(&events).unwrap())
}

fn override_turn(path: &str, stated: Value) -> (Vec<String>, Value, String) {
    let home = tempfile::tempdir().unwrap();
    let (base, seen) = self::provider();
    let mut row = json!({"id": "openrouter", "base_url": format!("{base}{path}"),
                         "headers": {"X-Tenant": "acme"},
                         "models": [{"id": "local", "name": "Local Model"}]});
    row.as_object_mut()
        .unwrap()
        .extend(stated.as_object().unwrap().clone());
    std::fs::create_dir(home.path().join(".oxap")).unwrap();
    let stored = json!({"openrouter": {"api_key": "fixture-stored-key"}});
    std::fs::write(home.path().join(".oxap/auth.json"), stored.to_string()).unwrap();
    let file = json!({"overrides": [row]});
    let model = "openrouter/openai-completions@local";
    provider_turn(home.path(), &file, &seen, model, &[])
}

#[test]
fn an_overridden_catalog_row_lists_and_runs_through_its_new_address_without_the_stored_key() {
    let (heads, listed, said) = override_turn("/v1", json!({}));
    let models = listed["models"].as_array().unwrap().iter();
    let named: Vec<_> = models
        .filter(|model| model["id"].as_str().unwrap().starts_with("openrouter/"))
        .map(|model| {
            (
                model["id"].as_str().unwrap(),
                model["display_name"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        named,
        [("openrouter/openai-completions@local", "Local Model")]
    );
    let asked = &heads[0];
    assert!(asked.starts_with("get /v1/models "), "{asked}");
    assert!(asked.contains("x-tenant: acme\r\n"), "{asked}");
    assert!(
        heads.iter().all(|head| !head.contains("authorization:")),
        "{heads:?}"
    );
    assert!(
        heads.iter().all(|head| !head.starts_with("post ")),
        "{heads:?}"
    );
    assert!(said.contains("run.failed") && !said.contains("fixture-stored-key"));
}

#[test]
fn an_override_that_forwards_the_credential_sends_the_stored_key_to_its_new_address() {
    let stated = json!({"carries_version": true, "forwards_credential": true});
    let (heads, _, said) = override_turn("/v1", stated);
    let head = heads.last().unwrap();
    assert!(head.starts_with("post /v1/chat/completions "), "{head}");
    assert!(head.contains("authorization: bearer fixture-stored-key\r\n"));
    assert!(head.contains("x-tenant: acme\r\n"), "{head}");
    assert!(said.contains("run.completed") && !said.contains("fixture-stored-key"));
}

#[test]
fn an_override_whose_listing_fails_offers_the_models_it_names() {
    let stated = json!({"carries_version": true, "forwards_credential": true});
    let (heads, listed, said) = override_turn("/proxy", stated);
    assert!(heads[0].starts_with("get /proxy/models "), "{heads:?}");
    let models = listed["models"].as_array().unwrap().iter();
    let local = models
        .filter(|model| model["id"] == "openrouter/openai-completions@local")
        .map(|model| model["display_name"].clone())
        .collect::<Vec<_>>();
    assert_eq!(local, [json!("Local Model")], "{listed}");
    let head = heads.last().unwrap();
    assert!(head.starts_with("post /proxy/chat/completions "), "{head}");
    assert!(said.contains("run.completed"));
}

#[test]
fn a_served_native_session_runs_on_a_custom_provider_from_the_home_provider_file() {
    let declared = json!({"id": "gateway", "auth": {"env": "GATEWAY_KEY"},
                          "headers": {"X-Tenant": {"env": "TENANT"}}});
    let environment = [("GATEWAY_KEY", "fixture-gateway-key"), ("TENANT", "acme")];
    let (heads, listed, said) = custom_turn(declared, &environment);
    let mut models = listed["models"].as_array().unwrap().iter();
    let local = models.find(|model| model["id"] == "gateway/openai-completions@local");
    assert_eq!(local.unwrap()["display_name"], "Local Model", "{listed}");
    assert!(!listed.to_string().contains("@other"), "{listed}");
    let head = heads.last().unwrap();
    assert!(head.starts_with("post /v1/chat/completions "), "{head}");
    assert!(head.contains("authorization: bearer fixture-gateway-key\r\n"));
    assert!(head.contains("x-tenant: acme\r\n"), "{head}");
    assert!(!said.contains("fixture-gateway-key"));
}

#[test]
fn a_provider_added_and_another_deleted_through_the_file_editor_serve_only_the_one_kept() {
    let home = tempfile::tempdir().unwrap();
    let (base, seen) = provider();
    let environment = [EnvironmentValue::new("HOME", home.path().to_str().unwrap())];
    let catalog = Catalog::embedded();
    for id in ["gateway", "spare"] {
        let base_url = format!("{base}/v1");
        let auth = NewAuth::Env("GATEWAY_KEY");
        let new = NewProvider {
            id,
            base_url: &base_url,
            api: None,
            auth,
        };
        add_provider(&new, catalog, &environment).unwrap();
    }
    delete_provider("spare", catalog, &environment).unwrap();
    let keyed = [("GATEWAY_KEY", "fixture-gateway-key")];
    let model = "gateway/openai-completions@local";
    let (heads, listed, said) = served_turn(home.path(), &seen, model, &keyed);
    let models = listed["models"].as_array().unwrap().iter();
    let mut ids: Vec<_> = models.filter_map(|model| model["id"].as_str()).collect();
    ids.retain(|id| id.starts_with("gateway/") || id.starts_with("spare/"));
    assert_eq!(
        ids,
        [
            "gateway/openai-completions@local",
            "gateway/openai-completions@other"
        ]
    );
    let head = heads.last().unwrap();
    assert!(head.starts_with("post /v1/chat/completions "), "{head}");
    assert!(head.contains("authorization: bearer fixture-gateway-key\r\n"));
    assert!(said.contains("run.completed") && !said.contains("fixture-gateway-key"));
}

#[test]
fn a_custom_provider_without_auth_sends_only_the_authorization_it_declares() {
    let declared = json!({"id": "gateway", "auth": "none",
                          "headers": {"Authorization": "Basic fixture"}});
    let (heads, _, _) = custom_turn(declared, &[]);
    let head = heads.last().unwrap();
    assert_eq!(head.matches("authorization:").count(), 1, "{head}");
    assert!(head.contains("authorization: basic fixture\r\n"), "{head}");
}

#[test]
fn a_custom_provider_lists_what_its_models_endpoint_names_with_its_key_and_headers() {
    let declared = json!({"id": "gateway", "auth": {"env": "GATEWAY_KEY"},
                          "headers": {"X-Tenant": {"env": "TENANT"}}, "models": []});
    let environment = [("GATEWAY_KEY", "fixture-gateway-key"), ("TENANT", "acme")];
    let (heads, listed, _) = custom_turn(declared, &environment);
    let asked = &heads[0];
    assert!(asked.starts_with("get /v1/models "), "{asked}");
    assert!(asked.contains("authorization: bearer fixture-gateway-key\r\n"));
    assert!(asked.contains("x-tenant: acme\r\n"), "{asked}");
    let models = listed["models"].as_array().unwrap().iter();
    let mut ids: Vec<_> = models.filter_map(|model| model["id"].as_str()).collect();
    ids.retain(|id| id.starts_with("gateway/"));
    assert_eq!(
        ids,
        [
            "gateway/openai-completions@local",
            "gateway/openai-completions@other"
        ]
    );
}

#[test]
fn a_deepseek_override_lists_through_its_new_address_on_the_completions_wire() {
    let home = tempfile::tempdir().unwrap();
    let (base, seen) = self::provider();
    let row = json!({"id": "deepseek", "base_url": base, "forwards_credential": true,
                     "models": [{"id": "local", "name": "Local Model"}]});
    std::fs::create_dir(home.path().join(".oxap")).unwrap();
    let stored = json!({"deepseek": {"api_key": "fixture-stored-key"}});
    std::fs::write(home.path().join(".oxap/auth.json"), stored.to_string()).unwrap();
    let file = json!({"overrides": [row]});
    let model = "deepseek/openai-completions@local";
    let (heads, listed, said) = provider_turn(home.path(), &file, &seen, model, &[]);
    assert!(heads[0].starts_with("get /v1/models "), "{heads:?}");
    let models = listed["models"].as_array().unwrap().iter();
    let ids: Vec<_> = models
        .filter_map(|model| model["id"].as_str())
        .filter(|id| id.starts_with("deepseek/"))
        .collect();
    assert_eq!(ids, ["deepseek/openai-completions@local"], "{listed}");
    let head = heads.last().unwrap();
    assert!(head.starts_with("post /v1/chat/completions "), "{head}");
    assert!(said.contains("run.completed"));
}

#[test]
fn an_openai_codex_override_lists_the_models_it_names() {
    let home = tempfile::tempdir().unwrap();
    let (_, seen) = self::provider();
    let row = json!({"id": "openai-codex", "models": [{"id": "gpt-fixture", "name": "Fixture"}]});
    let file = json!({"overrides": [row]});
    let model = "openai-codex/openai-codex-responses@gpt-fixture";
    let (_, listed, _) = provider_turn(home.path(), &file, &seen, model, &[]);
    let models = listed["models"].as_array().unwrap().iter();
    let named: Vec<_> = models
        .filter(|model| model["id"].as_str().unwrap().starts_with("openai-codex/"))
        .map(|model| model["display_name"].as_str().unwrap())
        .collect();
    assert_eq!(named, ["Fixture"], "{listed}");
}
