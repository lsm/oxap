#![cfg(unix)]

use oxap_tools::permission::{Decision, Engine, Operation};

fn engine() -> Engine {
    Engine::new("/workspace")
}

#[test]
fn default_policy_allows_safe_shell_and_denies_destructive_shell() {
    let engine = engine();
    assert_eq!(
        engine.evaluate("shell", r#"{"command":"echo hello"}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("shell", r#"{"command":"echo hello; cat /etc/passwd"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("shell", r#"{"command":"echo hello\ncat /etc/passwd"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("shell", r#"{"command":"echo $(id)"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("shell", r#"{"command":"  echo  "}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("shell", r#"{"command":"echoes"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("shell", r#"{"command":"rm -rf /"}"#),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate("bash", r#"{"cmd":"sudo mkfs.ext4 /dev/sda"}"#),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate("exec", r#"{"script":":(){ :|:& };:"}"#),
        Decision::Deny
    );
    assert_eq!(engine.evaluate("shell", "{}"), Decision::Prompt);
}

#[test]
fn path_policy_allows_read_inside_workspace_and_denies_outside_write() {
    let engine = engine();
    assert_eq!(
        engine.evaluate("file:read", r#"{"path":"/workspace/src/main.zig"}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("file:read", r#"{"path":"src/main.zig"}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("file:read", r#"{"file_path":"/workspace"}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("file:read", r#"{"path":"/workspace2/a"}"#),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate(
            "file:read",
            r#"{"workspace_root":"/tmp","path":"secret.txt"}"#
        ),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate("file:write", r#"{"path":"/workspace/src/main.zig"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("file:write", r#"{"path":"/tmp/outside.txt"}"#),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate("file:write", r#"{"path":"../../etc/passwd"}"#),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate("file:write", r#"{"path":"/workspace/../tmp/outside.txt"}"#),
        Decision::Deny
    );
    assert_eq!(engine.evaluate("file:read", "{}"), Decision::Prompt);
}

#[test]
fn operation_inference_uses_token_boundaries() {
    let engine = engine();
    assert_eq!(
        engine.evaluate("thread_run", r#"{"path":"/workspace/src/main.zig"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("file_read", r#"{"path":"/workspace/src/main.zig"}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("ReadFile", r#"{"path":"/workspace/a"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("GREP", r#"{"path":"/workspace/a"}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("fs.rename", r#"{"path":"/workspace/a"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("read_write", r#"{"path":"/etc/a"}"#),
        Decision::Deny
    );
}

#[test]
fn an_external_tool_prompts_whatever_its_name_says_and_a_destructive_one_is_denied() {
    let engine = engine();
    let args = r#"{"path":"/workspace/a"}"#;
    assert_eq!(engine.evaluate("mcp_fs_read_file", args), Decision::Allow);
    assert_eq!(
        engine.evaluate_tool(Operation::External, "mcp_fs_read_file", args),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate_tool(Operation::Destructive, "mcp_fs_read_file", args),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate_tool(Operation::Read, "frobnicate", args),
        Decision::Allow
    );
}

#[test]
fn a_read_or_write_naming_a_workspace_root_outside_the_sessions_root_is_denied_and_shell_is_untouched(
) {
    let engine = engine();
    assert_eq!(
        engine.evaluate_tool(
            Operation::Read,
            "Read",
            r#"{"workspace_root":"/workspace/sub","path":"a.txt"}"#
        ),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate_tool(
            Operation::Read,
            "Read",
            r#"{"workspace_root":"/etc","path":"/workspace/a.txt"}"#
        ),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate_tool(
            Operation::Read,
            "Read",
            r#"{"workspace_root":"/workspace/../etc","path":"/workspace/a.txt"}"#
        ),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate_tool(
            Operation::Write,
            "Write",
            r#"{"workspace_root":"/tmp","path":"/workspace/a.txt"}"#
        ),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate_tool(
            Operation::Shell,
            "Shell",
            r#"{"workspace_root":"/tmp","command":"ls -la"}"#
        ),
        Decision::Prompt
    );
}

#[test]
fn the_workspace_boundary_reaches_read_and_write_only_never_shell_or_an_unknown_kind() {
    let engine = engine();
    assert_eq!(
        engine.evaluate("file:read", r#"{"path":"/etc/passwd"}"#),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate("file:write", r#"{"path":"/etc/passwd"}"#),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate("shell", r#"{"command":"cat /etc/passwd"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("shell", r#"{"workspace_root":"/etc","command":"pwd"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("frobnicate", r#"{"command":"cat /etc/shadow"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("frobnicate", r#"{"path":"/etc/shadow"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("frobnicate", r#"{"path":"../../etc/shadow"}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("shell", r#"{"workspace_root":"/","command":"rm -rf /"}"#),
        Decision::Deny
    );
}

#[test]
fn a_model_supplied_workspace_root_cannot_widen_the_root_the_boundary_is_measured_against() {
    let engine = engine();
    assert_eq!(
        engine.evaluate("file:read", r#"{"workspace_root":"/etc","path":"passwd"}"#),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate("file:read", r#"{"workspace_root":"/","path":"etc/passwd"}"#),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate(
            "file:write",
            r#"{"workspace_root":"/tmp","path":"../../etc/shadow"}"#
        ),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate(
            "file:read",
            r#"{"workspace_root":"/etc","path":"passwd","command":"true"}"#
        ),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate("file:read", r#"{"workspace_root":"","path":"src/a"}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("file:read", r#"{"workspace_root":"sub","path":"a"}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("file:read", r#"{"path":"src/main.zig"}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate(
            "file:read",
            r#"{"workspace_root":"/workspace","path":"src/main.zig"}"#
        ),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("file:read", r#"{"path":"src/../../etc/passwd"}"#),
        Decision::Deny
    );
}

#[test]
fn arguments_that_will_not_parse_prompt_rather_than_decide() {
    let engine = engine();
    assert_eq!(engine.evaluate("file:read", "not json"), Decision::Prompt);
    assert_eq!(
        engine.evaluate(
            "file:read",
            r#"{"path":"/etc/passwd","path":"/workspace/a"}"#
        ),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("file:read", r#"{"path":"/workspace/a","x":{"k":1,"k":2}}"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("file:read", r#"["/workspace/a"]"#),
        Decision::Prompt
    );
    assert_eq!(
        engine.evaluate("shell", r#"{"command":7,"cmd":"echo hi"}"#),
        Decision::Allow
    );
}

#[test]
fn a_path_beyond_128_segments_or_the_path_limit_is_outside_the_workspace() {
    let engine = engine();
    let deep = format!(r#"{{"path":"{}"}}"#, "a/".repeat(128));
    assert_eq!(engine.evaluate("file:read", &deep), Decision::Deny);
    let shallow = format!(r#"{{"path":"{}"}}"#, "a/".repeat(127));
    assert_eq!(engine.evaluate("file:read", &shallow), Decision::Allow);
    let long = format!(r#"{{"path":"{}"}}"#, "a".repeat(5000));
    assert_eq!(engine.evaluate("file:read", &long), Decision::Deny);
}

#[test]
fn bypass_allows_everything_and_a_new_root_moves_the_boundary() {
    let mut engine = engine();
    engine.set_bypass_all(true);
    assert_eq!(
        engine.evaluate("shell", r#"{"command":"rm -rf /"}"#),
        Decision::Allow
    );
    assert_eq!(engine.evaluate("file:read", "not json"), Decision::Allow);
    engine.set_bypass_all(false);
    engine.set_workspace_root("/etc");
    assert_eq!(
        engine.evaluate("file:read", r#"{"path":"/etc/passwd"}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("file:read", r#"{"path":"/workspace/a"}"#),
        Decision::Deny
    );
}
