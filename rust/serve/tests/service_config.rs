#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};

use serde_json::{json, Value};

fn server(home: &Path, config: &Value, flags: &[&str]) -> Command {
    let path = home.join("service.json");
    std::fs::write(&path, config.to_string()).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_oxap-rust-hub"));
    command
        .args(["serve", "--config", path.to_str().unwrap()])
        .args(flags)
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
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
        ("save_sessions", json!(true)),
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
        (agent("adapters", json!({"type": "oxap"})), "oxap"),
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
fn a_yaml_document_is_unavailable_and_a_missing_one_is_a_read_error() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("service.yaml");
    let said = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oxap-rust-hub"));
        let output = command.args(["serve", "--config"]).arg(&path).output();
        let output = output.unwrap();
        assert_eq!(output.status.code(), Some(1));
        String::from_utf8(output.stderr).unwrap()
    };
    let missing = said();
    assert!(missing.contains("No such file"), "{missing}");
    assert!(!missing.contains("unavailable"), "{missing}");
    std::fs::write(&path, "agent:\n  stdio: multi_session\n").unwrap();
    let yaml = said();
    assert!(yaml.contains("unavailable"), "{yaml}");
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
