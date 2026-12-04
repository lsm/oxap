#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use oxap_provider::{ContentPart, TextPart, ToolCall, ToolResult};
use oxap_tools::{
    process,
    shell::{run, Error, Shelled},
    tool::{execute, shell_tool, tools},
};
use serde_json::{json, Value};

fn never() -> bool {
    false
}

fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

fn shell(root: &Path, command: &str) -> Shelled {
    run(root, command, Duration::from_secs(10), &never).unwrap()
}

fn call(arguments: Value) -> ToolResult {
    execute(&ToolCall {
        id: "call-1".into(),
        name: "Shell".into(),
        arguments: arguments.to_string(),
        thought_signature: None,
    })
    .unwrap()
}

fn text(body: &str, is_error: bool) -> ToolResult {
    ToolResult {
        tool_call_id: "call-1".into(),
        tool_name: "Shell".into(),
        parts: vec![ContentPart::Text(TextPart { text: body.into() })],
        is_error,
        ..ToolResult::default()
    }
}

fn assert_text(mut got: ToolResult, body: &str) {
    got.details = None;
    assert_eq!(got, text(body, false));
}

#[test]
fn the_shell_definition_carries_the_zig_name_and_required_arguments() {
    let names: Vec<_> = tools().into_iter().map(|tool| tool.name).collect();
    assert_eq!(names, ["Read", "Edit", "Write", "Shell"]);
    let tool = shell_tool();
    assert_eq!(
        tool.parameters["required"],
        json!(["description", "workspace_root", "command"])
    );
    assert_eq!(tool.parameters["additionalProperties"], json!(false));
    assert!(tool
        .description
        .starts_with("Run a shell command in the workspace"));
}

#[test]
fn a_shell_call_answers_with_stdout_and_stderr() {
    let (_dir, root) = root();
    let command = "echo hello; echo oops >&2; exit 3";
    let got = call(json!({"workspace_root": root, "command": command}));
    assert_text(got, "stdout:\nhello\n\nstderr:\noops\n");
}

#[test]
fn the_filesystem_root_is_a_workspace() {
    let got = call(json!({"workspace_root": "/", "command": "pwd", "timeout_ms": 10000}));
    assert_text(got, "stdout:\n/\n\nstderr:\n");
}

#[test]
fn a_command_past_its_timeout_is_reported_in_the_text_not_as_an_error() {
    let (_dir, root) = root();
    let got = call(json!({"workspace_root": root, "command": "sleep 1", "timeout_ms": 1}));
    let details = got.details.as_ref().unwrap();
    assert_eq!(details["err"], "Timeout");
    assert_eq!(details["raw_bytes"], 0);
    assert_eq!(details["working_directory_observed"], false);
    assert_text(got, "shell command failed: Timeout");
    let huge = call(json!({"workspace_root": root, "command": "echo ok", "timeout_ms": u64::MAX}));
    assert_text(huge, "stdout:\nok\n\nstderr:\n");
}

#[test]
fn a_command_whose_output_exceeds_the_cap_fails_promptly() {
    let (_dir, root) = root();
    let started = Instant::now();
    let command = "head -c 20000000 /dev/zero | tr '\\0' x";
    let got = call(json!({"workspace_root": root, "command": command, "timeout_ms": 60000}));
    assert_text(got, "shell command failed: StreamTooLong");
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn a_background_call_outside_a_session_is_refused_and_not_run() {
    let (_dir, root) = root();
    let args = json!({"workspace_root": root, "command": "touch ran", "run_in_background": true});
    assert_eq!(
        call(args),
        text("Tool execution failed: BackgroundJobsUnavailable", true)
    );
    assert!(!root.join("ran").exists());
}

#[test]
fn a_workspace_root_that_is_relative_or_missing_is_refused() {
    let (_dir, root) = root();
    let relative = call(json!({"workspace_root": "rel", "command": "true"}));
    assert_eq!(
        relative,
        text("Tool execution failed: WorkspaceRootMustBeAbsolute", true)
    );
    let missing = call(json!({"workspace_root": root.join("gone"), "command": "true"}));
    assert_eq!(missing, text("Tool execution failed: FileNotFound", true));
    assert!(matches!(
        run(Path::new("rel"), "true", Duration::from_secs(1), &never),
        Err(Error::WorkspaceRootMustBeAbsolute)
    ));
}

#[test]
fn a_cancelled_call_runs_nothing() {
    let (_dir, root) = root();
    let got = run(&root, "touch ran", Duration::from_secs(5), &|| true);
    assert!(matches!(got, Err(Error::Run(process::Error::Cancelled))));
    assert!(!root.join("ran").exists());
}

#[test]
fn the_reported_directory_is_where_the_command_ended() {
    let (_dir, root) = root();
    let moved = shell(&root, "mkdir -p sub && cd sub && pwd");
    assert_eq!(moved.working_directory, root.join("sub"));
    assert!(moved.working_directory_observed);
    assert_eq!(
        moved.stdout,
        format!("{}\n", root.join("sub").display()).as_bytes()
    );
    std::os::unix::fs::symlink(root.join("sub"), root.join("alias")).unwrap();
    let logical = shell(&root, "cd alias && true");
    assert_eq!(logical.working_directory, root.join("alias"));
    let dotted = shell(&root.join("sub/.."), "true");
    assert_eq!(dotted.working_directory, root);
}

#[test]
fn a_command_that_stays_or_replaces_the_shell_reports_the_start_directory() {
    let (_dir, root) = root();
    for command in ["true", "exec pwd", "set -- clobbered; pwd"] {
        let got = shell(&root, command);
        assert_eq!(got.working_directory, root, "{command}");
    }
    let trapped = shell(&root, "trap 'echo from-the-trap' EXIT");
    assert_eq!(trapped.stdout, b"from-the-trap\n");
    assert_eq!(trapped.working_directory, root);
}

#[test]
fn the_command_sees_no_positional_parameters() {
    let (_dir, root) = root();
    let got = shell(&root, "printf '[%s][%s][%s]' \"$1\" \"$2\" \"$#\"");
    assert_eq!(got.stdout, b"[][][0]");
}

#[test]
fn a_command_that_exits_early_or_is_killed_is_unobserved_at_the_start_directory() {
    let (_dir, root) = root();
    for command in [
        "mkdir -p sub && cd sub && set -e && false",
        "mkdir -p sub && cd sub && exit 0",
        "cd / && kill -9 $$",
    ] {
        let got = shell(&root, command);
        assert_eq!(got.working_directory, root, "{command}");
        assert!(!got.working_directory_observed, "{command}");
    }
}

#[test]
fn a_command_cannot_mask_its_exit_status_by_leaving_ifs_set() {
    let (_dir, root) = root();
    assert_eq!(shell(&root, "IFS=1; false").status.code(), Some(1));
    assert_eq!(shell(&root, "IFS=12; exit 10").status.code(), Some(10));
}

#[test]
fn the_marker_directory_is_private_while_the_command_runs_and_gone_after() {
    let name = "the_marker_directory_is_private_while_the_command_runs_and_gone_after";
    let Some(base) = std::env::var_os("OXAP_TOOLS_SHELL_TMPDIR") else {
        let (_dir, base) = root();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--test-threads=1"])
            .env("OXAP_TOOLS_SHELL_TMPDIR", &base)
            .env("TMPDIR", format!("{}//", base.display()))
            .status()
            .unwrap();
        assert!(status.success());
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 0);
        return;
    };
    let (_dir, root) = root();
    let pattern = format!("{}/oxap-cwd-*", Path::new(&base).display());
    let listed = shell(&root, &format!("ls -ld {pattern}"));
    let listed = String::from_utf8(listed.stdout).unwrap();
    assert_eq!(listed.lines().count(), 1, "{listed}");
    assert!(listed.starts_with("drwx------"), "{listed}");
}
