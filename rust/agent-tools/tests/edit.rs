#![cfg(unix)]

use std::path::{Path, PathBuf};

use oxap_provider::{ContentPart, TextPart, ToolCall, ToolResult};
use oxap_tools::{
    text::line_hash,
    tool::{edit_tool, execute, tools},
};
use serde_json::{json, Value};

fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

fn hash(line: &str) -> String {
    line_hash(line.as_bytes())
}

fn edit(root: &Path, mut args: Value) -> ToolResult {
    args["workspace_root"] = json!(root);
    args["path"] = args.get("path").cloned().unwrap_or(json!("a.txt"));
    execute(&ToolCall {
        id: "call-1".into(),
        name: "Edit".into(),
        arguments: args.to_string(),
        thought_signature: None,
    })
    .unwrap()
}

fn text(result: &ToolResult) -> (&str, bool) {
    match result.parts.as_slice() {
        [ContentPart::Text(TextPart { text })] => (text, result.is_error),
        other => panic!("{other:?}"),
    }
}

fn file(root: &Path) -> String {
    std::fs::read_to_string(root.join("a.txt")).unwrap()
}

#[test]
fn edit_sits_between_read_and_write_with_the_zig_schema() {
    let names: Vec<_> = tools().into_iter().map(|tool| tool.name).collect();
    assert_eq!(names, ["Read", "Edit", "Write", "Shell"]);
    let tool = edit_tool();
    assert_eq!(
        tool.parameters["required"],
        json!(["description", "workspace_root", "path", "operation"])
    );
    assert_eq!(
        tool.parameters["properties"]["operation"]["enum"],
        json!([
            "find_replace",
            "line_replace",
            "insert",
            "delete",
            "hash_replace",
            "hash_range_replace"
        ])
    );
    assert_eq!(tool.parameters["additionalProperties"], json!(false));
    assert!(tool.description.starts_with("Apply structured edits:"));
}

#[test]
fn find_replace_replaces_every_occurrence_and_reports_the_count() {
    let (_dir, root) = root();
    std::fs::write(root.join("a.txt"), "aaa world world\n").unwrap();
    let got = edit(
        &root,
        json!({"operation": "find_replace", "find": "world", "replace": "zig"}),
    );
    assert_eq!(text(&got), ("edited a.txt: 2 replacement(s)", false));
    let mut details = got.details.unwrap();
    assert!(details
        .as_object_mut()
        .unwrap()
        .remove("duration_ms")
        .unwrap()
        .is_u64());
    assert_eq!(
        details,
        json!({"ok": true, "path": "a.txt", "operation": "find_replace",
            "raw_bytes": 16, "returned_bytes": 12, "replacement_count": 2})
    );
    assert!(got.artifacts.is_empty());
    assert_eq!(file(&root), "aaa zig zig\n");
    let got = edit(
        &root,
        json!({"operation": "find_replace", "find": "aa", "replace": "b"}),
    );
    assert_eq!(text(&got), ("edited a.txt: 1 replacement(s)", false));
    assert_eq!(file(&root), "ba zig zig\n");
}

#[test]
fn line_replace_insert_and_delete_rewrite_whole_lines() {
    let (_dir, root) = root();
    std::fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let got = edit(
        &root,
        json!({"operation": "line_replace", "start_line": 2, "end_line": 2, "content": "TWO"}),
    );
    assert_eq!(text(&got), ("edited a.txt: 1 replacement(s)", false));
    assert_eq!(file(&root), "one\nTWO\nthree\n");
    edit(
        &root,
        json!({"operation": "line_replace", "start_line": 2, "content": "two"}),
    );
    assert_eq!(file(&root), "one\ntwo\nthree\n");
    let got = edit(
        &root,
        json!({"operation": "insert", "start_line": 2, "content": "INSERTED"}),
    );
    assert_eq!(text(&got), ("edited a.txt: 0 replacement(s)", false));
    assert_eq!(got.details.unwrap()["replacement_count"], 0);
    assert_eq!(file(&root), "one\nINSERTED\ntwo\nthree\n");
    edit(&root, json!({"operation": "delete", "start_line": 2}));
    assert_eq!(file(&root), "one\ntwo\nthree\n");
    edit(
        &root,
        json!({"operation": "insert", "start_line": 4, "content": "four"}),
    );
    assert_eq!(file(&root), "one\ntwo\nthree\nfour");
    edit(
        &root,
        json!({"operation": "line_replace", "start_line": 1, "end_line": 1, "content": "ONE\n"}),
    );
    assert_eq!(file(&root), "ONE\ntwo\nthree\nfour");
}

#[test]
fn hash_anchored_replacements_apply_when_the_hashes_are_fresh() {
    let (_dir, root) = root();
    std::fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let got = edit(
        &root,
        json!({"operation": "hash_replace", "start_line": 2, "line_hash": hash("two"), "content": "TWO"}),
    );
    assert_eq!(text(&got), ("edited a.txt: 1 replacement(s)", false));
    assert_eq!(file(&root), "one\nTWO\nthree\n");
    edit(
        &root,
        json!({"operation": "hash_range_replace", "start_line": 1, "end_line": 3, "start_hash": hash("one"), "end_hash": hash("three"), "content": "all"}),
    );
    assert_eq!(file(&root), "all");
}

#[test]
fn insert_and_delete_check_an_anchor_only_when_given_one() {
    let (_dir, root) = root();
    std::fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    edit(
        &root,
        json!({"operation": "insert", "start_line": 2, "line_hash": hash("two"), "content": "inserted"}),
    );
    assert_eq!(file(&root), "one\ninserted\ntwo\nthree\n");
    edit(
        &root,
        json!({"operation": "delete", "start_line": 1, "end_line": 2, "start_hash": hash("one"), "end_hash": hash("inserted")}),
    );
    assert_eq!(file(&root), "two\nthree\n");
}

#[test]
fn a_refused_edit_answers_with_the_zig_error_name_and_leaves_the_file_alone() {
    let (_dir, root) = root();
    let stale = hash("stale");
    let cases = [
        (
            json!({"operation": "find_replace", "find": "", "replace": "x"}),
            "EmptyFind",
        ),
        (
            json!({"operation": "find_replace", "find": "absent", "replace": "x"}),
            "FindNotFound",
        ),
        (
            json!({"operation": "find_replace", "find": "one"}),
            "MissingRequiredArgument",
        ),
        (
            json!({"operation": "line_replace", "content": "x"}),
            "InvalidLineRange",
        ),
        (
            json!({"operation": "line_replace", "start_line": 3, "end_line": 1, "content": "x"}),
            "InvalidLineRange",
        ),
        (
            json!({"operation": "line_replace", "start_line": 9, "content": "x"}),
            "LineOutOfBounds",
        ),
        (
            json!({"operation": "line_replace", "start_line": 2, "end_line": 9, "content": "x"}),
            "LineOutOfBounds",
        ),
        (
            json!({"operation": "delete", "start_line": 9}),
            "LineOutOfBounds",
        ),
        (
            json!({"operation": "insert", "start_line": 9, "content": "x"}),
            "LineOutOfBounds",
        ),
        (
            json!({"operation": "insert", "start_line": 2, "line_hash": "00", "content": "x"}),
            "StaleHash",
        ),
        (
            json!({"operation": "delete", "start_line": 1, "end_line": 2, "start_hash": "00"}),
            "StaleHash",
        ),
        (
            json!({"operation": "delete", "start_line": 1, "end_line": 2, "end_hash": stale}),
            "StaleHash",
        ),
        (
            json!({"operation": "delete", "start_hash": hash("one")}),
            "LineOutOfBounds",
        ),
        (
            json!({"operation": "hash_replace", "start_line": 2, "line_hash": "00", "content": "x"}),
            "StaleHash",
        ),
        (
            json!({"operation": "hash_replace", "start_line": 2, "line_hash": hash("two").to_uppercase(), "content": "x"}),
            "StaleHash",
        ),
        (
            json!({"operation": "hash_replace", "start_line": 7, "line_hash": hash("two"), "content": "x"}),
            "LineOutOfBounds",
        ),
        (
            json!({"operation": "hash_range_replace", "start_line": 2, "end_line": 1, "start_hash": "", "end_hash": "", "content": "x"}),
            "InvalidLineRange",
        ),
        (
            json!({"operation": "hash_range_replace", "start_line": 1, "end_line": 2, "start_hash": hash("one"), "end_hash": stale, "content": "x"}),
            "StaleHash",
        ),
        (json!({"operation": "rename"}), "InvalidEditOperation"),
        (json!({"operation": 1}), "InvalidArgumentType"),
        (
            json!({"operation": "rename", "path": "missing"}),
            "FileNotFound",
        ),
        (
            json!({"operation": "rename", "path": "../a.txt"}),
            "PathEscapesWorkspace",
        ),
    ];
    for (args, error) in cases {
        std::fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
        let got = edit(&root, args.clone());
        let want = format!("Tool execution failed: {error}");
        assert_eq!(text(&got), (want.as_str(), true), "{args}");
        assert_eq!(file(&root), "one\ntwo\n", "{args}");
    }
}

#[test]
fn a_binary_file_is_refused_before_the_operation_is_read() {
    let (_dir, root) = root();
    std::fs::write(root.join("bin.dat"), b"a\x00b").unwrap();
    let got = edit(&root, json!({"operation": "rename", "path": "bin.dat"}));
    assert_eq!(
        text(&got),
        ("Tool execution failed: BinaryFileRejected", true)
    );
    assert_eq!(std::fs::read(root.join("bin.dat")).unwrap(), b"a\x00b");
}
