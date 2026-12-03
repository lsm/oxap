#![cfg(unix)]

use std::path::Path;

use oxap_provider::{ContentPart, ToolCall};
use oxap_tools::tool::execute;
use serde_json::json;

fn answer(id: &str, root: &Path, command: &str) -> String {
    let arguments = json!({"description": "d", "workspace_root": root, "command": command});
    let result = execute(&ToolCall {
        id: id.into(),
        name: "Shell".into(),
        arguments: arguments.to_string(),
        thought_signature: None,
    })
    .unwrap();
    assert!(!result.is_error);
    match result.parts.as_slice() {
        [ContentPart::Text(part)] => part.text.clone(),
        other => panic!("unexpected parts {other:?}"),
    }
}

#[test]
fn output_past_20_kib_is_saved_under_the_process_directory_and_answered_as_head_and_tail() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path().canonicalize().unwrap();
    let process = tempfile::tempdir().unwrap();
    std::env::set_current_dir(process.path()).unwrap();
    let saved = process
        .path()
        .canonicalize()
        .unwrap()
        .join(".oxap/tool-artifacts");

    let inline = answer("at-limit", &root, "head -c 20463 /dev/zero | tr '\\0' x");
    assert_eq!(inline, format!("stdout:\n{}\nstderr:\n", "x".repeat(20463)));
    assert!(!saved.exists());

    let over = answer("over-limit", &root, "head -c 20464 /dev/zero | tr '\\0' x");
    let over_file = saved.join("Shell_over-limit.txt");
    let over_full = format!("stdout:\n{}\nstderr:\n", "x".repeat(20464));
    assert_eq!(std::fs::read_to_string(&over_file).unwrap(), over_full);
    assert!(over.contains(&format!(
        "(20481 bytes, 3 lines) is saved at {}; read the rest with Shell",
        over_file.display()
    )));

    let lines = answer("call:1/x", &root, "printf 'line %04d\\n' $(seq 0 2999)");
    let file = saved.join("Shell_call_1_x.txt");
    let mut full = String::from("stdout:\n");
    (0..3000).for_each(|i| full.push_str(&format!("line {i:04}\n")));
    full.push_str("\nstderr:\n");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), full);
    assert!(lines.starts_with("stdout:\nline 0000\nline 0001\n"));
    assert!(lines.ends_with("line 2999\n\nstderr:\n"));
    let marker = format!(
        " lines omitted. The full output (30017 bytes, 3003 lines) is saved at {}; read the rest with Shell, for example grep or sed -n on that file ...",
        file.display()
    );
    let markers: Vec<_> = lines.lines().filter(|l| l.starts_with("... ")).collect();
    assert_eq!(markers.len(), 1);
    assert!(markers[0].ends_with(&marker), "{}", markers[0]);
    assert!(lines
        .lines()
        .filter(|l| !l.starts_with("... "))
        .all(
            |l| ["stdout:", "", "stderr:"].contains(&l) || (l.starts_with("line ") && l.len() == 9)
        ));
    assert!(lines.len() < 20 * 1024 + 300);
}
