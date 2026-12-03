#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use oxap_provider::{ContentPart, ToolCall, ToolResult};
use oxap_tools::{
    jobs::Jobs,
    permission::Operation,
    tool::{execute, execute_in, operation, shell_job_tool},
};
use serde_json::{json, Value};

const TICKING: &str = "i=0; while true; do echo tick $i; i=$((i+1)); sleep 0.05; done";

fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

fn call(jobs: &Jobs, name: &str, arguments: Value) -> ToolResult {
    execute_in(
        jobs,
        &ToolCall {
            id: format!("call-{name}"),
            name: name.into(),
            arguments: arguments.to_string(),
            thought_signature: None,
        },
    )
    .unwrap()
}

fn body(result: &ToolResult) -> &str {
    match &result.parts[..] {
        [ContentPart::Text(part)] => &part.text,
        other => panic!("{other:?}"),
    }
}

fn start(jobs: &Jobs, root: &Path, command: &str) -> String {
    start_with(jobs, root, command, json!({}))
}

fn start_with(jobs: &Jobs, root: &Path, command: &str, extra: Value) -> String {
    let mut arguments =
        json!({"workspace_root": root, "command": command, "run_in_background": true});
    arguments
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let started = call(jobs, "Shell", arguments);
    assert!(!started.is_error, "{started:?}");
    let text = body(&started);
    let id = text
        .strip_prefix("started background job ")
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let path = format!(".oxap/jobs/{id}.log");
    assert_eq!(
        started.details,
        Some(json!({"ok": true, "task_id": id, "output_path": path}))
    );
    assert!(started.artifacts.is_empty());
    assert_eq!(
        text,
        format!("started background job {id}; its stdout and stderr go to {path}. Read that file for output, and pass its path to ShellJob to check or stop the job. It ends when the session closes or at its time limit of at most 1 hour.")
    );
    path
}

fn report(jobs: &Jobs, root: &Path, path: &str, kill: bool) -> Value {
    let result = call(
        jobs,
        "ShellJob",
        json!({"workspace_root": root, "path": path, "kill": kill}),
    );
    assert!(!result.is_error, "{result:?}");
    let report: Value = serde_json::from_str(body(&result)).unwrap();
    assert_eq!(result.details.as_ref(), Some(&report));
    assert!(result.artifacts.is_empty());
    report
}

fn settled(jobs: &Jobs, root: &Path, path: &str) -> Value {
    let by = Instant::now() + Duration::from_secs(5);
    loop {
        let got = report(jobs, root, path, false);
        if got["status"] != "running" || Instant::now() > by {
            return got;
        }
        sleep(Duration::from_millis(20));
    }
}

fn wait_for(root: &Path, path: &str, needle: &str) {
    let by = Instant::now() + Duration::from_secs(5);
    while Instant::now() < by {
        if fs::read_to_string(root.join(path)).is_ok_and(|text| text.contains(needle)) {
            return;
        }
        sleep(Duration::from_millis(20));
    }
    panic!("{needle} never reached {path}");
}

fn quiet(root: &Path, path: &str) -> bool {
    let before = fs::read(root.join(path)).unwrap().len();
    sleep(Duration::from_millis(300));
    fs::read(root.join(path)).unwrap().len() == before
}

#[test]
fn a_background_job_outlives_its_call_and_ends_when_the_session_jobs_end() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let path = start(&jobs, &root, TICKING);
    wait_for(&root, &path, "tick 3");
    let running = report(&jobs, &root, &path, false);
    assert_eq!(running["status"], "running");
    assert!(running["bytes"].as_u64().unwrap() > 0);
    assert_eq!(running["output_path"], path.as_str());
    assert!(running["task_id"]
        .as_str()
        .is_some_and(|id| path.contains(id)));
    drop(jobs);
    assert!(quiet(&root, &path));
}

#[test]
fn shell_job_reports_a_finished_job_and_ends_a_running_one_on_kill() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let quick = start(&jobs, &root, "echo done; exit 3");
    let slow = start(&jobs, &root, TICKING);
    let finished = settled(&jobs, &root, &quick);
    let id = finished["task_id"].clone();
    assert_eq!(
        finished,
        json!({"task_id": id, "status": "exited", "exit_code": 3, "signal": null, "reason": null, "wake_rule_set": null, "bytes": 5, "output_path": quick})
    );
    assert_eq!(fs::read_to_string(root.join(&quick)).unwrap(), "done\n");
    wait_for(&root, &slow, "tick 1");
    assert_eq!(report(&jobs, &root, &slow, true)["status"], "killed");
    assert!(quiet(&root, &slow));
    assert_eq!(report(&jobs, &root, &slow, false)["status"], "killed");
}

#[test]
fn a_job_whose_command_exits_ends_what_it_left_running() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let path = start(
        &jobs,
        &root,
        "(while true; do echo tick >> left.log; sleep 0.05; done) & echo started; sleep 0.3; exit 0",
    );
    wait_for(&root, &path, "started");
    wait_for(&root, "left.log", "tick");
    assert_eq!(settled(&jobs, &root, &path)["status"], "exited");
    assert!(quiet(&root, "left.log"));
}

#[test]
fn shell_job_refuses_a_path_no_job_wrote() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let result = call(
        &jobs,
        "ShellJob",
        json!({"workspace_root": root, "path": ".oxap/jobs/job-9.log"}),
    );
    assert!(result.is_error);
    assert_eq!(body(&result), "Tool execution failed: UnknownJob");
    assert_eq!(result.details, None);
}

#[test]
fn a_session_answers_foreground_calls_as_before_and_leaves_other_tools_alone() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let result = call(
        &jobs,
        "Shell",
        json!({"workspace_root": root, "command": "echo hi"}),
    );
    assert_eq!(body(&result), "stdout:\nhi\n\nstderr:\n");
    assert!(!root.join(".oxap").exists());
    let other = ToolCall {
        id: "call-x".into(),
        name: "Elsewhere".into(),
        arguments: "{}".into(),
        thought_signature: None,
    };
    assert_eq!(execute_in(&jobs, &other), None);
    assert_eq!(execute(&other), None);
}

#[test]
fn the_shell_job_definition_carries_the_zig_name_and_required_arguments() {
    let tool = shell_job_tool();
    assert_eq!(tool.name, "ShellJob");
    assert_eq!(
        tool.parameters["required"],
        json!(["description", "workspace_root", "path"])
    );
    assert!(tool.description.starts_with("Report a background job"));
    assert_eq!(operation("ShellJob"), Some(Operation::Read));
}

#[test]
fn a_background_job_is_ended_at_its_timeout_and_reported_as_reaching_its_time_limit() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let path = start_with(&jobs, &root, TICKING, json!({"timeout_ms": 300}));
    wait_for(&root, &path, "tick 1");
    let ended = settled(&jobs, &root, &path);
    assert_eq!(ended["status"], "killed");
    assert_eq!(ended["reason"], "time_limit");
    assert_eq!(ended["exit_code"], Value::Null);
    assert!(quiet(&root, &path));
}

#[test]
fn a_timeout_above_the_session_limit_and_no_timeout_are_both_held_to_the_limit() {
    let (_dir, root) = root();
    let jobs = Jobs::with_limit(Duration::from_millis(300));
    let above = start_with(&jobs, &root, TICKING, json!({"timeout_ms": 7_200_000}));
    let unset = start(&jobs, &root, TICKING);
    for path in [above, unset] {
        let ended = settled(&jobs, &root, &path);
        assert_eq!(ended["status"], "killed");
        assert_eq!(ended["reason"], "time_limit");
    }
}

#[test]
fn a_job_killed_before_its_limit_keeps_the_kill_as_its_only_reason() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let path = start_with(&jobs, &root, TICKING, json!({"timeout_ms": 300}));
    assert_eq!(report(&jobs, &root, &path, true)["status"], "killed");
    sleep(Duration::from_millis(500));
    let ended = report(&jobs, &root, &path, false);
    assert_eq!(ended["status"], "killed");
    assert_eq!(ended["reason"], Value::Null);
}

fn noticed(jobs: &Jobs) -> oxap_tools::jobs::Notice {
    let by = Instant::now() + Duration::from_secs(5);
    while !jobs.notice_waiting() && Instant::now() < by {
        sleep(Duration::from_millis(5));
    }
    jobs.take_notice().expect("no notice was owed")
}

fn id_of(path: &str) -> &str {
    path.trim_start_matches(".oxap/jobs/")
        .trim_end_matches(".log")
}

#[test]
fn a_finished_job_is_noticed_once_with_how_it_ended_and_the_end_of_its_output() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let path = start(&jobs, &root, "echo early; echo late; exit 3");
    let notice = noticed(&jobs);
    let id = id_of(&path);
    assert_eq!(notice.task_id, id);
    assert_eq!(
        notice.text,
        format!("[SYSTEM NOTIFICATION - NOT USER INPUT]\nBackground job {id} exited with code 3. Its output is in {path}; the end of it:\nearly\nlate\n")
    );
    assert!(!jobs.notice_waiting());
    assert!(jobs.take_notice().is_none());
}

#[test]
fn a_job_ended_at_its_limit_is_noticed_with_the_limit_in_whole_seconds() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    start_with(&jobs, &root, "sleep 30", json!({"timeout_ms": 300}));
    let notice = noticed(&jobs);
    assert!(notice.text.contains(" was ended because it reached its time limit of 1 seconds; no command may run longer than 1 hour. "), "{}", notice.text);
}

#[test]
fn a_job_the_model_killed_owes_no_notice() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let path = start(&jobs, &root, TICKING);
    assert_eq!(report(&jobs, &root, &path, true)["status"], "killed");
    assert!(!jobs.notice_waiting());
    assert!(jobs.take_notice().is_none());
}

#[test]
fn every_job_ended_since_the_last_take_shares_one_notice_and_each_end_calls_ready() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    jobs.set_ready(Some(Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    })));
    let first = start(&jobs, &root, "echo one");
    let second = start(&jobs, &root, "echo two");
    settled(&jobs, &root, &first);
    settled(&jobs, &root, &second);
    let by = Instant::now() + Duration::from_secs(5);
    while calls.load(Ordering::SeqCst) < 2 && Instant::now() < by {
        sleep(Duration::from_millis(5));
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let notice = jobs.take_notice().unwrap();
    assert_eq!(notice.task_id, id_of(&first));
    let parts: Vec<&str> = notice.text.split("\n\n[SYSTEM NOTIFICATION").collect();
    assert_eq!(parts.len(), 2, "{}", notice.text);
    assert!(parts[0].contains(id_of(&first)) && parts[0].ends_with("one\n"));
    assert!(parts[1].contains(id_of(&second)) && parts[1].ends_with("two\n"));
}

#[test]
fn a_notice_whose_tail_starts_inside_a_character_is_still_text() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    start(
        &jobs,
        &root,
        "i=0; while [ $i -lt 1500 ]; do printf '\u{e9}'; i=$((i+1)); done; printf x",
    );
    let notice = noticed(&jobs);
    assert!(!notice.text.contains("(not text)"));
    assert!(notice.text.ends_with("\u{e9}\u{e9}x"));
    let tail = notice.text.rsplit_once(":\n").unwrap().1;
    assert_eq!(tail.len(), 2047);
}

#[test]
fn a_ready_callback_may_take_the_notice_and_replace_itself() {
    let (_dir, root) = root();
    let jobs = Arc::new(Jobs::new());
    let (sent, taken) = std::sync::mpsc::channel();
    let held = Arc::downgrade(&jobs);
    jobs.set_ready(Some(Arc::new(move || {
        let Some(jobs) = held.upgrade() else { return };
        if jobs.notice_waiting() {
            let _ = sent.send(jobs.take_notice());
            jobs.set_ready(None);
        }
    })));
    let path = start(&jobs, &root, "echo one");
    let notice = taken
        .recv_timeout(Duration::from_secs(5))
        .expect("the callback never took the notice")
        .unwrap();
    assert_eq!(notice.task_id, id_of(&path));
    assert_eq!(settled(&jobs, &root, &path)["status"], "exited");
}

#[test]
fn killing_a_running_job_returns_while_the_ready_callback_reads_the_jobs() {
    let (_dir, root) = root();
    let jobs = Arc::new(Jobs::new());
    let (sent, called) = std::sync::mpsc::channel();
    let held = Arc::downgrade(&jobs);
    jobs.set_ready(Some(Arc::new(move || {
        let Some(jobs) = held.upgrade() else { return };
        let _ = sent.send(jobs.notice_waiting());
    })));
    let path = start(&jobs, &root, TICKING);
    wait_for(&root, &path, "tick 1");
    let (killed, reported) = std::sync::mpsc::channel();
    let killer = jobs.clone();
    let shared_root = root.clone();
    std::thread::spawn(move || {
        let _ = killed.send(report(&killer, &shared_root, &path, true));
    });
    let report = reported
        .recv_timeout(Duration::from_secs(5))
        .expect("the kill never returned");
    assert_eq!(report["status"], "killed");
    assert_eq!(called.recv_timeout(Duration::from_secs(5)), Ok(false));
}

#[test]
fn the_ready_callback_of_a_job_that_exits_at_once_finds_its_notice_owed() {
    let (_dir, root) = root();
    let jobs = Arc::new(Jobs::new());
    let (sent, seen) = std::sync::mpsc::channel();
    let held = Arc::downgrade(&jobs);
    jobs.set_ready(Some(Arc::new(move || {
        let Some(jobs) = held.upgrade() else { return };
        let _ = sent.send(jobs.notice_waiting());
    })));
    for _ in 0..20 {
        start(&jobs, &root, "exit 0");
        assert_eq!(seen.recv_timeout(Duration::from_secs(5)), Ok(true));
        assert!(jobs.take_notice().is_some());
    }
}
