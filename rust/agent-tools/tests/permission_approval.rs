#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;

use oxap_tools::permission::{home_permissions_path, Approval, Call, Decision, Engine, Operation};

struct Recorder {
    calls: Arc<AtomicUsize>,
}

impl Recorder {
    fn new() -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn engine(&self, path: &Path, answer: Approval) -> Engine {
        let calls = Arc::clone(&self.calls);
        Engine::open("/workspace", path)
            .expect("open")
            .with_approver(move |_call: &Call| {
                calls.fetch_add(1, Ordering::SeqCst);
                answer
            })
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

fn store() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("state").join("permissions.json");
    (dir, path)
}

const WRITE_FILE: &str = r#"{"path":"/workspace/file.txt"}"#;

#[test]
fn a_prompting_call_asks_the_approver_and_takes_its_one_shot_answer() {
    let (_dir, path) = store();
    let recorder = Recorder::new();
    let mut engine = recorder.engine(&path, Approval::Approve);
    assert_eq!(engine.approve("file:write", WRITE_FILE), Approval::Approve);
    assert_eq!(recorder.calls(), 1);

    let mut engine = recorder.engine(&path, Approval::Reject);
    assert_eq!(engine.approve("file:write", WRITE_FILE), Approval::Reject);
    assert_eq!(recorder.calls(), 2);
    assert_eq!(engine.evaluate("file:write", WRITE_FILE), Decision::Prompt);
    assert!(!path.exists());
}

#[test]
fn an_allowed_or_denied_call_never_reaches_the_approver() {
    let (_dir, path) = store();
    let recorder = Recorder::new();
    let mut engine = recorder.engine(&path, Approval::ApproveAlways);
    assert_eq!(
        engine.approve("file:read", r#"{"path":"/workspace/a"}"#),
        Approval::Approve
    );
    assert_eq!(
        engine.approve("file:write", r#"{"path":"/tmp/outside.txt"}"#),
        Approval::Reject
    );
    assert_eq!(recorder.calls(), 0);
}

#[test]
fn a_prompting_call_with_no_approver_is_rejected() {
    let (_dir, path) = store();
    let mut engine = Engine::open("/workspace", &path).expect("open");
    assert_eq!(engine.approve("file:write", WRITE_FILE), Approval::Reject);
}

#[test]
fn malformed_arguments_reject_without_asking() {
    let (_dir, path) = store();
    let recorder = Recorder::new();
    let mut engine = recorder.engine(&path, Approval::Approve);
    assert_eq!(engine.evaluate("file:write", "{"), Decision::Prompt);
    assert_eq!(engine.approve("file:write", "{"), Approval::Reject);
    assert_eq!(recorder.calls(), 0);
}

#[test]
fn bypass_approves_everything_without_asking() {
    let (_dir, path) = store();
    let recorder = Recorder::new();
    let mut engine = recorder.engine(&path, Approval::Reject);
    engine.set_bypass_all(true);
    assert_eq!(
        engine.approve("file:write", r#"{"path":"/tmp/outside.txt"}"#),
        Approval::Approve
    );
    assert_eq!(engine.approve("file:write", "{"), Approval::Approve);
    assert_eq!(recorder.calls(), 0);
}

#[test]
fn approve_always_is_remembered_across_a_reopen() {
    let (_dir, path) = store();
    let recorder = Recorder::new();
    let mut engine = recorder.engine(&path, Approval::ApproveAlways);
    assert_eq!(
        engine.approve("file:write", WRITE_FILE),
        Approval::ApproveAlways
    );

    let mut engine = recorder.engine(&path, Approval::Reject);
    assert_eq!(engine.evaluate("file:write", WRITE_FILE), Decision::Allow);
    assert_eq!(engine.approve("file:write", WRITE_FILE), Approval::Approve);
    assert_eq!(recorder.calls(), 1);
}

#[test]
fn reject_always_is_remembered_across_a_reopen() {
    let (_dir, path) = store();
    let recorder = Recorder::new();
    let mut engine = recorder.engine(&path, Approval::RejectAlways);
    let command = r#"{"command":"ls -la"}"#;
    assert_eq!(engine.approve("shell", command), Approval::RejectAlways);
    assert_eq!(
        fs::read_to_string(&path).expect("saved"),
        r#"{"decisions":[{"tool_name":"shell","operation":"shell","command":"ls -la","decision":"deny"}]}"#
    );

    let mut engine = recorder.engine(&path, Approval::Approve);
    assert_eq!(engine.evaluate("shell", command), Decision::Deny);
    assert_eq!(engine.approve("shell", command), Approval::Reject);
    assert_eq!(
        engine.evaluate("shell", r#"{"command":"ls"}"#),
        Decision::Prompt
    );
    assert_eq!(recorder.calls(), 1);
}

#[test]
fn approve_always_scopes_a_relative_path_to_its_absolute_form() {
    let (_dir, path) = store();
    let recorder = Recorder::new();
    let mut engine = recorder.engine(&path, Approval::ApproveAlways);
    assert_eq!(
        engine.approve("file:write", r#"{"path":"src/main.zig"}"#),
        Approval::ApproveAlways
    );
    assert_eq!(
        engine.evaluate("file:write", r#"{"path":"/workspace/src/main.zig"}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("file:write", r#"{"path":"/workspace/src/other.zig"}"#),
        Decision::Prompt
    );
    assert_eq!(
        fs::read_to_string(&path).expect("saved"),
        r#"{"decisions":[{"tool_name":"file:write","operation":"write","path":"/workspace/src/main.zig","decision":"allow"}]}"#
    );
}

#[test]
fn approve_always_without_a_scope_answers_once_and_remembers_nothing() {
    let (_dir, path) = store();
    let recorder = Recorder::new();
    let mut engine = recorder.engine(&path, Approval::ApproveAlways);
    let args = r#"{"unknown_path_key":"/workspace/file.txt"}"#;
    assert_eq!(engine.approve("file:write", args), Approval::Approve);
    assert_eq!(engine.approve("file:write", args), Approval::Approve);
    assert_eq!(recorder.calls(), 2);
    assert!(!path.exists());
}

#[test]
fn a_remembered_path_matches_its_normalized_equivalents() {
    let (_dir, path) = store();
    let mut engine = Engine::open("/workspace", &path).expect("open");
    engine
        .persist_decision(
            &Call {
                tool_name: "file:write".into(),
                args_json: "{}".into(),
                operation: Operation::Write,
                path: Some("a.txt".into()),
                command: None,
                workspace_root: None,
            },
            Decision::Deny,
        )
        .expect("persist");
    assert_eq!(
        engine.evaluate("file:write", r#"{"path":"/workspace/a.txt"}"#),
        Decision::Deny
    );
    assert_eq!(
        engine.evaluate("file:write", r#"{"path":"./a.txt"}"#),
        Decision::Deny
    );
}

#[test]
fn an_always_that_cannot_be_saved_degrades_to_one_shot() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("permissions.json");
    let recorder = Recorder::new();
    let mut approving = recorder.engine(&path, Approval::ApproveAlways);
    let mut rejecting = recorder.engine(&path, Approval::RejectAlways);
    fs::create_dir(&path).expect("block the file");
    assert_eq!(
        approving.approve("file:write", WRITE_FILE),
        Approval::Approve
    );
    assert_eq!(
        rejecting.approve("shell", r#"{"command":"ls -la"}"#),
        Approval::Reject
    );
    assert_eq!(recorder.calls(), 2);
    assert_eq!(
        approving.evaluate("file:write", WRITE_FILE),
        Decision::Prompt
    );
}

#[test]
fn a_destructive_call_is_denied_even_after_an_always() {
    let (_dir, path) = store();
    let mut engine = Engine::open("/workspace", &path).expect("open");
    engine
        .persist_decision(
            &Call {
                tool_name: "mcp_fs_drop".into(),
                args_json: "{}".into(),
                operation: Operation::Destructive,
                path: None,
                command: None,
                workspace_root: None,
            },
            Decision::Allow,
        )
        .expect("persist");
    assert_eq!(
        engine.evaluate_tool(Operation::Destructive, "mcp_fs_drop", "{}"),
        Decision::Deny
    );
}

#[test]
fn a_foreign_workspace_root_is_denied_before_a_remembered_answer() {
    let (_dir, path) = store();
    let mut engine = Engine::open("/workspace", &path).expect("open");
    engine
        .persist_decision(
            &Call {
                tool_name: "Write".into(),
                args_json: "{}".into(),
                operation: Operation::Write,
                path: Some("/workspace/a.txt".into()),
                command: None,
                workspace_root: None,
            },
            Decision::Allow,
        )
        .expect("persist");
    assert_eq!(
        engine.evaluate_tool(
            Operation::Write,
            "Write",
            r#"{"workspace_root":"/workspace","path":"/workspace/a.txt"}"#
        ),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate_tool(
            Operation::Write,
            "Write",
            r#"{"workspace_root":"/tmp","path":"/workspace/a.txt"}"#
        ),
        Decision::Deny
    );
}

#[test]
fn a_file_written_by_the_zig_engine_loads() {
    let (_dir, path) = store();
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(
        &path,
        r#"{"decisions":[{"tool_name":"file:write","operation":"write","path":"/workspace/a.txt","decision":"allow"},{"tool_name":"shell","operation":"shell","command":"make","decision":"deny"},{"tool_name":"frob","operation":"bogus","decision":"prompt"}]}"#,
    )
    .expect("write");
    let engine = Engine::open("/workspace", &path).expect("open");
    assert_eq!(
        engine.evaluate("file:write", r#"{"path":"a.txt"}"#),
        Decision::Allow
    );
    assert_eq!(
        engine.evaluate("shell", r#"{"command":"make"}"#),
        Decision::Deny
    );
}

#[test]
fn a_permissions_file_that_will_not_parse_is_refused() {
    let (_dir, path) = store();
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    for corrupt in [
        "{not json",
        "[]",
        r#"{"decisions":{}}"#,
        r#"{"decisions":[{"operation":"write","decision":"allow"}]}"#,
        r#"{"decisions":[{"tool_name":"x","decision":"maybe"}]}"#,
    ] {
        fs::write(&path, corrupt).expect("write");
        assert!(Engine::open("/workspace", &path).is_err(), "{corrupt}");
    }
}

fn shell(command: &str) -> Call {
    Call {
        tool_name: "shell".into(),
        args_json: "{}".into(),
        operation: Operation::Shell,
        path: None,
        command: Some(command.into()),
        workspace_root: None,
    }
}

fn saved(path: &Path, command: &str) -> Decision {
    Engine::open("/workspace", path)
        .expect("reopen")
        .evaluate_call(&shell(command))
}

#[test]
fn two_open_sessions_keep_each_others_saved_answers() {
    let (_dir, path) = store();
    let mut first = Engine::open("/workspace", &path).expect("open");
    let mut second = Engine::open("/workspace", &path).expect("open");
    first
        .persist_decision(&shell("make deploy"), Decision::Deny)
        .expect("first");
    second
        .persist_decision(&shell("make test"), Decision::Deny)
        .expect("second");
    assert_eq!(saved(&path, "make deploy"), Decision::Deny);
    assert_eq!(saved(&path, "make test"), Decision::Deny);
}

#[test]
fn a_newer_answer_from_another_session_outlasts_an_older_one() {
    let (_dir, path) = store();
    let mut first = Engine::open("/workspace", &path).expect("open");
    let mut second = Engine::open("/workspace", &path).expect("open");
    first
        .persist_decision(&shell("make deploy"), Decision::Allow)
        .expect("older");
    second
        .persist_decision(&shell("make deploy"), Decision::Deny)
        .expect("newer");
    first
        .persist_decision(&shell("make test"), Decision::Allow)
        .expect("unrelated");
    assert_eq!(saved(&path, "make deploy"), Decision::Deny);
    assert_eq!(first.evaluate_call(&shell("make deploy")), Decision::Deny);
    assert_eq!(saved(&path, "make test"), Decision::Allow);
}

#[test]
fn an_answer_removed_from_the_file_is_not_restored_by_an_open_session() {
    let (_dir, path) = store();
    let mut engine = Engine::open("/workspace", &path).expect("open");
    engine
        .persist_decision(&shell("make deploy"), Decision::Allow)
        .expect("persist");
    fs::write(&path, r#"{"decisions":[]}"#).expect("remove");
    engine
        .persist_decision(&shell("make test"), Decision::Allow)
        .expect("persist");
    assert_eq!(saved(&path, "make deploy"), Decision::Prompt);
    assert_eq!(
        engine.evaluate_call(&shell("make deploy")),
        Decision::Prompt
    );
    assert_eq!(saved(&path, "make test"), Decision::Allow);
}

#[test]
fn answers_saved_at_the_same_moment_are_all_kept() {
    const SESSIONS: usize = 8;
    const ANSWERS: usize = 10;
    let (_dir, path) = store();
    let start = Barrier::new(SESSIONS);
    thread::scope(|scope| {
        for session in 0..SESSIONS {
            let (path, start) = (&path, &start);
            scope.spawn(move || {
                let mut engine = Engine::open("/workspace", path).expect("open");
                start.wait();
                for answer in 0..ANSWERS {
                    let call = shell(&format!("make {session}-{answer}"));
                    engine
                        .persist_decision(&call, Decision::Deny)
                        .expect("persist");
                }
            });
        }
    });
    for session in 0..SESSIONS {
        for answer in 0..ANSWERS {
            let command = format!("make {session}-{answer}");
            assert_eq!(saved(&path, &command), Decision::Deny, "{command}");
        }
    }
}

#[test]
fn the_default_store_lives_in_the_oxap_state_directory() {
    assert_eq!(
        home_permissions_path(Path::new("/home/u")),
        Path::new("/home/u/.oxap/permissions.json")
    );
}
