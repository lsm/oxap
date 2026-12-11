#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use oxap_provider::{ContentPart, ToolCall, ToolResult};
use oxap_tools::{
    jobs::{Cause, Error, Jobs, Status, Task},
    tool::execute_in,
};
use serde_json::{json, Value};

const TICKING: &str = "i=0; while true; do echo tick $i; i=$((i+1)); sleep 0.05; done";

fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

fn call(jobs: &Jobs, id: &str, name: &str, arguments: Value) -> ToolResult {
    let result = execute_in(
        jobs,
        &ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: arguments.to_string(),
            thought_signature: None,
        },
    )
    .unwrap();
    assert!(!result.is_error, "{result:?}");
    result
}

fn body(result: &ToolResult) -> &str {
    match &result.parts[..] {
        [ContentPart::Text(part)] => &part.text,
        other => panic!("{other:?}"),
    }
}

fn start(jobs: &Jobs, root: &Path, id: &str, command: &str, extra: Value) -> String {
    let mut arguments =
        json!({"workspace_root": root, "command": command, "run_in_background": true});
    arguments
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let started = call(jobs, id, "Shell", arguments);
    body(&started)
        .strip_prefix("started background job ")
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned()
}

fn task(jobs: &Jobs, task_id: &str) -> Task {
    jobs.tasks()
        .into_iter()
        .find(|task| task.task_id == task_id)
        .unwrap()
}

fn settled(jobs: &Jobs, task_id: &str) -> Task {
    let by = Instant::now() + Duration::from_secs(5);
    loop {
        let got = task(jobs, task_id);
        if got.status != Status::Running || Instant::now() > by {
            return got;
        }
        sleep(Duration::from_millis(20));
    }
}

fn quiet(root: &Path, task_id: &str) -> bool {
    let path = root.join(format!(".oxap/jobs/{task_id}.log"));
    let before = fs::read(&path).unwrap().len();
    sleep(Duration::from_millis(300));
    fs::read(&path).unwrap().len() == before
}

#[test]
fn each_task_names_its_tool_call_and_how_it_ended() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let completed = start(&jobs, &root, "call-ok", "exit 0", json!({}));
    let failed = start(&jobs, &root, "call-bad", "exit 3", json!({}));
    let running = start(&jobs, &root, "call-run", TICKING, json!({}));
    let killed = start(&jobs, &root, "call-kill", TICKING, json!({}));
    let expired = start(
        &jobs,
        &root,
        "call-late",
        "sleep 30",
        json!({"timeout_ms": 300}),
    );
    call(
        &jobs,
        "call-check",
        "ShellJob",
        json!({"workspace_root": root, "path": format!(".oxap/jobs/{killed}.log"), "kill": true}),
    );
    let ended: Vec<Task> = [&completed, &failed, &killed, &expired]
        .into_iter()
        .map(|id| settled(&jobs, id))
        .collect();
    let seen: Vec<(&str, Status, Option<Cause>)> = ended
        .iter()
        .map(|task| (task.tool_call_id.as_str(), task.status, task.cause))
        .collect();
    assert_eq!(
        seen,
        [
            ("call-ok", Status::Completed, Some(Cause::Finished)),
            ("call-bad", Status::Failed, Some(Cause::Finished)),
            (
                "call-kill",
                Status::Cancelled,
                Some(Cause::CancelledByModel)
            ),
            ("call-late", Status::Failed, Some(Cause::Expired)),
        ]
    );
    let mut orders: Vec<u64> = ended.iter().map(|task| task.ended_order).collect();
    orders.sort();
    orders.dedup();
    assert_eq!(orders.len(), 4);
    assert!(orders[0] >= 1);
    let live = task(&jobs, &running);
    assert_eq!(
        (
            live.tool_call_id.as_str(),
            live.status,
            live.cause,
            live.ended_order
        ),
        ("call-run", Status::Running, None, 0)
    );
    assert_eq!(jobs.tasks().len(), 5);
}

#[test]
fn tasks_for_a_call_are_only_the_jobs_that_call_started() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let mine = start(&jobs, &root, "call-mine", "sleep 30", json!({}));
    start(&jobs, &root, "call-other", "sleep 30", json!({}));
    let named: Vec<String> = jobs
        .tasks_for_call(Some("call-mine"))
        .into_iter()
        .map(|task| task.task_id)
        .collect();
    assert_eq!(named, [mine]);
    assert!(jobs.tasks_for_call(Some("call-none")).is_empty());
    assert_eq!(jobs.tasks_for_call(None).len(), 2);
}

#[test]
fn the_host_cancels_a_running_task_once_and_it_owes_no_notice() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let running = start(&jobs, &root, "call-run", TICKING, json!({}));
    assert!(jobs.cancel_task(&running).unwrap());
    let cancelled = task(&jobs, &running);
    assert_eq!(cancelled.status, Status::Cancelled);
    assert_eq!(cancelled.cause, Some(Cause::CancelledByHost));
    assert!(quiet(&root, &running));
    assert!(!jobs.cancel_task(&running).unwrap());
    assert!(!jobs.notice_waiting());
    assert!(matches!(
        jobs.cancel_task("job-9-000000000000"),
        Err(Error::UnknownJob)
    ));
}

#[test]
fn cancelling_a_task_that_already_ended_changes_nothing() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let done = start(&jobs, &root, "call-ok", "exit 0", json!({}));
    settled(&jobs, &done);
    assert!(!jobs.cancel_task(&done).unwrap());
    let ended = task(&jobs, &done);
    assert_eq!(
        (ended.status, ended.cause),
        (Status::Completed, Some(Cause::Finished))
    );
    assert!(jobs.notice_waiting());
}

#[test]
fn task_output_pages_by_raw_offset_and_reads_only_whole_characters() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let written = r"printf 'A\303\251\377Z\342\202'";
    let done = start(&jobs, &root, "call-out", written, json!({}));
    settled(&jobs, &done);
    let all = jobs.output_task(&done, 0).unwrap();
    assert_eq!(
        (all.text.as_str(), all.next, all.ended),
        ("Aé\u{fffd}Z\u{fffd}", 7, true)
    );
    let rest = jobs.output_task(&done, 3).unwrap();
    assert_eq!((rest.text.as_str(), rest.next), ("\u{fffd}Z\u{fffd}", 7));
    for inside in [2, 8] {
        let refused = jobs.output_task(&done, inside);
        assert!(matches!(refused, Err(Error::InvalidOffset)), "{inside}");
    }
    let unknown = jobs.output_task("job-9-000000000000", 0);
    assert!(matches!(unknown, Err(Error::UnknownJob)));
}

#[test]
fn a_running_task_holds_back_a_split_character_and_a_finished_one_ends_after_its_last_page() {
    let (_dir, root) = root();
    let jobs = Jobs::new();
    let split = start(
        &jobs,
        &root,
        "call-split",
        r"printf 'a\303'; sleep 30",
        json!({}),
    );
    let by = Instant::now() + Duration::from_secs(5);
    while jobs.output_task(&split, 0).unwrap().next == 0 && Instant::now() < by {
        sleep(Duration::from_millis(20));
    }
    let held = jobs.output_task(&split, 0).unwrap();
    assert_eq!((held.text.as_str(), held.next, held.ended), ("a", 1, false));
    let long = start(
        &jobs,
        &root,
        "call-long",
        "head -c 40000 /dev/zero | tr '\\000' x",
        json!({}),
    );
    settled(&jobs, &long);
    let first = jobs.output_task(&long, 0).unwrap();
    assert_eq!(
        (first.text.len(), first.next, first.ended),
        (32768, 32768, false)
    );
    let last = jobs.output_task(&long, first.next).unwrap();
    assert_eq!(
        (last.text.len(), last.next, last.ended),
        (7232, 40000, true)
    );
}
