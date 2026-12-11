#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use oxap_provider::{ToolCall, ToolResult};
use oxap_tools::{
    jobs::{Cause, Jobs, Status},
    tool::{execute_in, execute_in_cancellable},
};
use serde_json::json;

fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

fn shell(jobs: &Jobs, root: &Path, background: bool) -> ToolResult {
    let arguments = json!({
        "workspace_root": root,
        "command": "sleep 30",
        "run_in_background": background,
    });
    execute_in(
        jobs,
        &ToolCall {
            id: "call-run".into(),
            name: "Shell".into(),
            arguments: arguments.to_string(),
            thought_signature: None,
        },
    )
    .unwrap()
}

fn moving() -> Jobs {
    Jobs::new().with_foreground_budget(Duration::from_millis(50))
}

fn settled(jobs: &Jobs) -> (Status, Option<Cause>) {
    let by = Instant::now() + Duration::from_secs(5);
    while jobs.tasks()[0].status == Status::Running && Instant::now() < by {
        sleep(Duration::from_millis(5));
    }
    let task = &jobs.tasks()[0];
    (task.status, task.cause)
}

fn still_running(jobs: &Jobs) -> bool {
    sleep(Duration::from_millis(100));
    jobs.tasks()[0].status == Status::Running
}

#[test]
fn cancelling_the_run_ends_the_command_it_moved_and_reports_nothing() {
    let (_dir, root) = root();
    let jobs = moving();
    jobs.begin_run();
    shell(&jobs, &root, false);
    jobs.end_moved();
    assert_eq!(
        settled(&jobs),
        (Status::Cancelled, Some(Cause::CancelledByHost))
    );
    assert!(!jobs.notice_waiting());
    assert!(jobs.take_notice().is_none());
}

#[test]
fn a_command_that_moves_just_after_its_runs_cancel_is_ended_too() {
    let (_dir, root) = root();
    let jobs = moving();
    jobs.begin_run();
    jobs.end_moved();
    shell(&jobs, &root, false);
    assert_eq!(
        settled(&jobs),
        (Status::Cancelled, Some(Cause::CancelledByHost))
    );
    assert!(!jobs.notice_waiting());
}

#[test]
fn the_next_runs_commands_survive_the_last_runs_cancel() {
    let (_dir, root) = root();
    let jobs = moving();
    jobs.begin_run();
    jobs.end_moved();
    jobs.begin_run();
    shell(&jobs, &root, false);
    assert!(still_running(&jobs));
}

#[test]
fn a_later_runs_cancel_leaves_a_job_an_earlier_run_moved_alone() {
    let (_dir, root) = root();
    let jobs = moving();
    jobs.begin_run();
    shell(&jobs, &root, false);
    jobs.begin_run();
    jobs.end_moved();
    assert!(still_running(&jobs));
}

#[test]
fn a_runs_cancel_leaves_a_background_job_it_started_alone() {
    let (_dir, root) = root();
    let jobs = moving();
    jobs.begin_run();
    shell(&jobs, &root, true);
    jobs.end_moved();
    assert!(still_running(&jobs));
}

fn alive(pid: &str) -> bool {
    let probe = std::process::Command::new("kill")
        .args(["-0", pid])
        .output();
    probe.unwrap().status.success()
}

#[test]
fn a_cancel_ends_a_foreground_command_and_what_it_started() {
    let (_dir, root) = root();
    let arguments = json!({
        "workspace_root": root,
        "command": "sleep 30 & echo $! > started; mv started child; wait",
    });
    let call = ToolCall {
        id: "call-run".into(),
        name: "Shell".into(),
        arguments: arguments.to_string(),
        thought_signature: None,
    };
    let child = root.join("child");
    let started = Instant::now();
    let result = execute_in_cancellable(&Jobs::new(), &call, &|| child.exists()).unwrap();
    assert!(result.is_error);
    assert!(started.elapsed() < Duration::from_secs(10));
    let pid = std::fs::read_to_string(&child).unwrap();
    let by = Instant::now() + Duration::from_secs(5);
    while alive(pid.trim()) && Instant::now() < by {
        sleep(Duration::from_millis(10));
    }
    assert!(!alive(pid.trim()));
}

#[test]
fn a_background_shell_call_in_a_cancelled_run_starts_no_job() {
    let (_dir, root) = root();
    let arguments =
        json!({"workspace_root": root, "command": "sleep 30", "run_in_background": true});
    let call = ToolCall {
        id: "call-run".into(),
        name: "Shell".into(),
        arguments: arguments.to_string(),
        thought_signature: None,
    };
    let jobs = Jobs::new();
    let result = execute_in_cancellable(&jobs, &call, &|| true).unwrap();
    assert!(result.is_error);
    assert!(jobs.tasks().is_empty());
}
