#![cfg(unix)]

use std::path::Path;

use oxap_provider::{ContentPart, ToolCall, ToolResult};
use oxap_tools::registry::Registry;
use oxap_tools::tool::execute;
use serde_json::json;

fn answer(id: &str, root: &Path, command: &str, compact: bool) -> ToolResult {
    let arguments = json!({"description": "d", "workspace_root": root, "command": command, "compact_output": compact});
    let call = ToolCall {
        id: id.into(),
        name: "Shell".into(),
        arguments: arguments.to_string(),
        thought_signature: None,
    };
    let result = if compact {
        let mut registry = Registry::new();
        registry.register_defaults().unwrap();
        registry.resolve("Shell").unwrap().run(&call)
    } else {
        execute(&call).unwrap()
    };
    assert!(!result.is_error);
    result
}

fn text(result: &ToolResult) -> &str {
    match result.parts.as_slice() {
        [ContentPart::Text(part)] => &part.text,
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

    let inline = answer(
        "at-limit",
        &root,
        "head -c 20463 /dev/zero | tr '\\0' x",
        true,
    );
    assert_eq!(
        text(&inline),
        format!("stdout:\n{}\nstderr:\n", "x".repeat(20463))
    );
    let details = inline.details.as_ref().unwrap();
    assert_eq!(details["raw_bytes"], 20463);
    assert_eq!(details["stdout_bytes"], 20463);
    assert_eq!(details["stderr_bytes"], 0);
    assert_eq!(details["exit_code"], 0);
    assert_eq!(details["signal"], json!(null));
    assert_eq!(details["working_directory"], json!(root));
    assert_eq!(details["working_directory_observed"], true);
    assert!(details.get("compressed").is_none());
    assert!(inline.artifacts.is_empty());
    assert!(!saved.exists());

    let over = answer(
        "over-limit",
        &root,
        "head -c 20464 /dev/zero | tr '\\0' x",
        false,
    );
    let over_file = saved.join("Shell_over-limit.txt");
    let over_full = format!("stdout:\n{}\nstderr:\n", "x".repeat(20464));
    assert_eq!(std::fs::read_to_string(&over_file).unwrap(), over_full);
    assert!(text(&over).contains(&format!(
        "(20481 bytes, 3 lines) is saved at {}; read the rest with Shell",
        over_file.display()
    )));

    let result = answer(
        "call:1/x",
        &root,
        "printf 'line %04d\\n' $(seq 0 2999)",
        true,
    );
    let lines = text(&result);
    let details = result.details.as_ref().unwrap();
    let uri = ".oxap/tool-artifacts/Shell_call_1_x.txt";
    assert_eq!(details["raw_bytes"], 30017);
    assert_eq!(details["returned_bytes"], lines.len());
    assert_eq!(details["saved_bytes"], 30017 - lines.len());
    assert_eq!(details["compressed"], true);
    assert_eq!(details["artifact_path"], uri);
    assert_eq!(details["details"]["raw_bytes"], 30000);
    assert_eq!(
        serde_json::to_value(&result.artifacts).unwrap(),
        json!([
            {"artifact_id": "Shell:call:1/x", "uri": uri, "byte_size": 30017}
        ])
    );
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
