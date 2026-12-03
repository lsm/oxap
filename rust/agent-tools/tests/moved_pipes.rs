#![cfg(unix)]

use std::time::Duration;

use oxap_provider::{ContentPart, ToolCall};
use oxap_tools::{jobs::Jobs, tool::execute_in};
use serde_json::json;

fn shell(jobs: &Jobs, root: &std::path::Path, command: &str) -> String {
    let result = execute_in(
        jobs,
        &ToolCall {
            id: "call-moved".into(),
            name: "Shell".into(),
            arguments: json!({"workspace_root": root, "command": command}).to_string(),
            thought_signature: None,
        },
    )
    .unwrap();
    match &result.parts[..] {
        [ContentPart::Text(part)] => part.text.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_command_started_while_a_job_runs_inherits_none_of_the_jobs_pipes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let jobs = Jobs::new();
    let before = shell(&jobs, &root, "ls /dev/fd | wc -l");
    let moving = Jobs::new().with_foreground_budget(Duration::from_millis(50));
    let moved = shell(&moving, &root, "sleep 30");
    assert!(moved.contains("still running"), "{moved}");
    let after = shell(&jobs, &root, "ls /dev/fd | wc -l");
    assert_eq!(before, after);
}
