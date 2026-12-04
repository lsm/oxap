#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use oxap_provider::{ContentPart, ToolCall, ToolResult};
use oxap_tools::{
    jobs::{Cause, Jobs, Notice, Status},
    tool::execute_in,
};
use serde_json::{json, Value};

fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

fn moved_case(jobs: &Jobs, root: &Path, command: &str, extra: Value) -> ToolResult {
    let mut arguments = json!({"workspace_root": root, "command": command});
    arguments
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    execute_in(
        jobs,
        &ToolCall {
            id: "call-moved".into(),
            name: "Shell".into(),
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

fn noticed(jobs: &Jobs) -> Notice {
    let by = Instant::now() + Duration::from_secs(5);
    while !jobs.notice_waiting() && Instant::now() < by {
        sleep(Duration::from_millis(5));
    }
    jobs.take_notice().expect("no notice")
}

#[test]
fn a_command_past_its_budget_returns_while_it_keeps_running_and_its_end_is_reported() {
    let (_dir, root) = root();
    let jobs = Jobs::new().with_foreground_budget(Duration::from_secs(1));
    let began = Instant::now();
    let result = moved_case(&jobs, &root, "echo early; sleep 4; echo late", json!({}));
    assert!(began.elapsed() < Duration::from_millis(3_500));
    assert!(!result.is_error, "{result:?}");
    let text = body(&result);
    assert!(text.contains("still running"), "{text}");
    assert!(text.contains("early"), "{text}");
    assert!(text.contains("wake_on"), "{text}");
    assert!(!text.contains("late"), "{text}");
    let task = &jobs.tasks()[0];
    assert_eq!(task.status, Status::Running);
    let output_path = format!(".oxap/jobs/{}.log", task.task_id);
    assert_eq!(
        result.details,
        Some(json!({
            "ok": true,
            "running": true,
            "task_id": task.task_id,
            "output_path": output_path,
            "bytes": 6,
        }))
    );
    let notice = noticed(&jobs);
    assert!(
        notice.text.contains("exited with code 0"),
        "{}",
        notice.text
    );
    assert!(notice.text.contains("early\nlate"), "{}", notice.text);
    let ended = &jobs.tasks()[0];
    assert_eq!(
        (ended.status, ended.cause),
        (Status::Completed, Some(Cause::Finished))
    );
}

#[test]
fn a_moved_result_shows_text_whose_last_bytes_cut_a_character_at_either_end() {
    let (_dir, root) = root();
    let jobs = Jobs::new().with_foreground_budget(Duration::from_secs(1));
    let result = moved_case(
        &jobs,
        &root,
        r#"awk 'BEGIN { for (i = 0; i < 3000; i++) printf "\303\251"; printf "tail\303" }'; sleep 30"#,
        json!({}),
    );
    let text = body(&result);
    assert!(text.contains("still running"), "{text}");
    assert!(!text.contains("(not text)"), "{text}");
    assert!(text.contains("tail"), "{text}");
}

#[test]
fn a_command_within_its_budget_answers_as_it_always_did_and_leaves_no_job() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let result = moved_case(&jobs, &root, "echo out; echo err 1>&2", json!({}));
    let text = body(&result);
    assert!(text.contains("stdout:\nout"), "{text}");
    assert!(text.contains("stderr:\nerr"), "{text}");
    assert!(jobs.tasks().is_empty());
}

#[test]
fn a_timeout_within_the_budget_keeps_the_command_in_the_foreground() {
    let (_dir, root) = root();
    let jobs = Jobs::new().with_foreground_budget(Duration::from_millis(500));
    let result = moved_case(&jobs, &root, "sleep 30", json!({"timeout_ms": 100}));
    assert_eq!(body(&result), "shell command failed: Timeout");
    assert!(jobs.tasks().is_empty());
}

#[test]
fn a_command_that_reaches_its_limit_is_ended_and_the_model_is_told_why() {
    let (_dir, root) = root();
    let jobs = Jobs::with_limit(Duration::from_millis(300))
        .with_foreground_budget(Duration::from_millis(50));
    moved_case(&jobs, &root, "sleep 30", json!({}));
    let notice = noticed(&jobs);
    assert!(
        notice.text.contains("reached its time limit"),
        "{}",
        notice.text
    );
    let task = &jobs.tasks()[0];
    let report = jobs
        .report(&format!(".oxap/jobs/{}.log", task.task_id), false)
        .unwrap();
    assert_eq!(report.reason, Some("time_limit"));
    assert_eq!(
        (task.status, task.cause),
        (Status::Failed, Some(Cause::Expired))
    );
}

#[test]
fn a_moved_commands_task_names_the_tool_call_that_started_it() {
    let (_dir, root) = root();
    let jobs = Jobs::new().with_foreground_budget(Duration::from_millis(50));
    moved_case(&jobs, &root, "sleep 30", json!({}));
    let task = &jobs.tasks()[0];
    assert_eq!(task.tool_call_id, "call-moved");
    assert_eq!(task.status, Status::Running);
}
