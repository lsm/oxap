use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

fn login(home: &Path, fixture: bool, args: &[&str], input: &str) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_oxap-rust-hub"));
    command
        .args(["auth", "login"])
        .args(args)
        .env_clear()
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if fixture {
        command.env("OXAP_TEST_FIXTURE_PROVIDER", "1");
    }
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

#[cfg(not(target_os = "macos"))]
fn stored(home: &Path) -> Value {
    let content = std::fs::read_to_string(home.join(".oxap/auth.json")).unwrap();
    serde_json::from_str(&content).unwrap()
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_fixture_login_reprompts_until_the_code_is_right_then_saves_the_credential() {
    let home = tempfile::tempdir().unwrap();
    let output = login(
        home.path(),
        true,
        &["--provider", "test-fixture"],
        "not-the-answer\nok\n",
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        "Auth flow started.\nhttps://example.invalid/makai-test-fixture-login\nEnter code 'ok' to complete fixture login.\nEnter fixture code: Invalid fixture code, try again.\nEnter fixture code: Login successful.\n"
    );
    assert_eq!(text(&output.stderr), "");
    let entry = &stored(home.path())["test-fixture"];
    assert_eq!(entry["refresh"], "fixture-refresh-token");
    assert_eq!(entry["access"], "fixture-access-token");
    assert_eq!(entry["provider_data"], r#"{"provider":"test-fixture"}"#);
    assert!(entry["expires"].as_i64().unwrap() > 0);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_json_fixture_login_reports_each_step_as_one_line_naming_the_provider() {
    let home = tempfile::tempdir().unwrap();
    let output = login(
        home.path(),
        true,
        &["--provider", "test-fixture", "--json"],
        "ok\n",
    );
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let lines: Vec<Value> = text(&output.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        lines,
        [
            json!({"type": "progress", "provider": "test-fixture", "message": "Auth flow started."}),
            json!({"type": "auth_url", "provider": "test-fixture", "url": "https://example.invalid/makai-test-fixture-login", "instructions": "Enter code 'ok' to complete fixture login."}),
            json!({"type": "prompt", "provider": "test-fixture", "message": "Enter fixture code:", "allow_empty": false}),
            json!({"type": "success", "provider": "test-fixture"}),
        ]
    );
    assert_eq!(
        stored(home.path())["test-fixture"]["access"],
        "fixture-access-token"
    );
}

#[test]
fn an_unknown_provider_fails_the_login_and_saves_nothing() {
    for (provider, fixture) in [("no-such-provider", true), ("test-fixture", false)] {
        let home = tempfile::tempdir().unwrap();
        let output = login(home.path(), fixture, &["--provider", provider], "");
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(text(&output.stdout), "Auth flow started.\n");
        assert_eq!(text(&output.stderr), "auth login failed: UnknownProvider\n");
        assert!(!home.path().join(".oxap").exists());
    }
}

#[test]
fn a_json_login_reports_its_failure_as_an_error_line() {
    let home = tempfile::tempdir().unwrap();
    let output = login(
        home.path(),
        false,
        &["--json", "--provider", "no-such-provider"],
        "",
    );
    assert_eq!(output.status.code(), Some(1));
    let last: Value = serde_json::from_str(text(&output.stdout).lines().last().unwrap()).unwrap();
    assert_eq!(
        last,
        json!({"type": "error", "provider": "no-such-provider", "code": "UnknownProvider", "message": "auth login failed"})
    );
}

#[test]
fn a_login_without_a_provider_is_a_usage_error() {
    let home = tempfile::tempdir().unwrap();
    for args in [
        &[][..],
        &["--provider"],
        &["--provider", "anthropic", "--bogus"],
    ] {
        let output = login(home.path(), false, args, "");
        assert_eq!(output.status.code(), Some(1));
        assert!(text(&output.stderr).contains("auth login --provider <id> [--json]"));
        assert!(text(&output.stderr).ends_with("error: InvalidArgument\n"));
    }
}

#[test]
fn a_cancelled_fixture_login_says_so_when_input_ends_before_the_code() {
    let home = tempfile::tempdir().unwrap();
    let output = login(home.path(), true, &["--provider", "test-fixture"], "");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(text(&output.stderr), "auth login cancelled\n");
    assert!(!home.path().join(".oxap").exists());
}

#[cfg(not(target_os = "macos"))]
#[test]
fn an_empty_answer_to_a_required_prompt_asks_again() {
    let home = tempfile::tempdir().unwrap();
    let output = login(home.path(), true, &["--provider", "test-fixture"], "\nok\n");
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(
        text(&output.stdout),
        "Auth flow started.\nhttps://example.invalid/makai-test-fixture-login\nEnter code 'ok' to complete fixture login.\nEnter fixture code: Enter fixture code: Login successful.\n"
    );
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_login_that_cannot_save_says_why() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join(".oxap")).unwrap();
    std::fs::write(home.path().join(".oxap/auth.json"), "not json").unwrap();
    let output = login(home.path(), true, &["--provider", "test-fixture"], "ok\n");
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output.stderr);
    assert!(
        stderr.starts_with(
            "auth login failed: CredentialNotSaved: the credential store is not valid JSON"
        ),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(home.path().join(".oxap/auth.json")).unwrap(),
        "not json"
    );
}

#[test]
fn a_login_without_a_home_fails_before_signing_in_and_writes_nowhere() {
    let cwd = tempfile::tempdir().unwrap();
    for home in [Some(""), None] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oxap-rust-hub"));
        command
            .args(["auth", "login", "--provider", "test-fixture"])
            .env_clear()
            .env("OXAP_TEST_FIXTURE_PROVIDER", "1")
            .current_dir(cwd.path())
            .stdin(Stdio::null());
        if let Some(home) = home {
            command.env("HOME", home);
        }
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(text(&output.stdout), "Auth flow started.\n");
        assert_eq!(
            text(&output.stderr),
            "auth login failed: CredentialNotSaved: HOME is not set\n"
        );
        assert!(!cwd.path().join(".oxap").exists());
    }
}
