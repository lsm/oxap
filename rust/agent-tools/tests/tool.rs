#![cfg(unix)]

use std::path::PathBuf;

use oxap_provider::{ContentPart, ImagePart, TextPart, ToolCall, ToolResult};
use oxap_tools::{
    permission::Operation,
    text::line_hash,
    tool::{execute, operation, read_tool, tools, write_tool},
};
use serde_json::{json, Value};

fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

fn call(name: &str, arguments: Value) -> ToolCall {
    ToolCall {
        id: "call-1".into(),
        name: name.into(),
        arguments: arguments.to_string(),
        thought_signature: None,
    }
}

fn text(name: &str, body: &str, is_error: bool) -> ToolResult {
    ToolResult {
        tool_call_id: "call-1".into(),
        tool_name: name.into(),
        parts: vec![ContentPart::Text(TextPart { text: body.into() })],
        is_error,
        ..ToolResult::default()
    }
}

fn take_details(result: &mut ToolResult) -> Value {
    let mut details = result.details.take().expect("structured tool details");
    assert!(details["duration_ms"].is_u64());
    details.as_object_mut().unwrap().remove("duration_ms");
    details
}

#[test]
fn the_read_and_write_definitions_carry_the_zig_names_and_required_arguments() {
    let names: Vec<_> = tools().into_iter().map(|tool| tool.name).collect();
    assert_eq!(names, ["Read", "Edit", "Write", "Shell"]);
    assert_eq!(
        read_tool().parameters["required"],
        json!(["description", "workspace_root", "path"])
    );
    assert_eq!(
        write_tool().parameters["required"],
        json!(["description", "workspace_root", "path", "content"])
    );
    assert_eq!(read_tool().parameters["additionalProperties"], json!(false));
    assert_eq!(
        write_tool().description,
        "Create or overwrite a file in the workspace."
    );
}

#[test]
fn a_write_call_writes_the_file_and_answers_with_its_size_and_path() {
    let (_dir, root) = root();
    let args =
        json!({"description": "d", "workspace_root": root, "path": "a.txt", "content": "hello"});
    let mut got = execute(&call("Write", args)).unwrap();
    assert_eq!(
        take_details(&mut got),
        json!({"ok": true, "path": "a.txt", "raw_bytes": 5, "returned_bytes": 22,
            "saved_bytes": 0, "compressed": false, "written_bytes": 5})
    );
    assert_eq!(got, text("Write", "wrote 5 bytes to a.txt", false));
    assert_eq!(std::fs::read(root.join("a.txt")).unwrap(), b"hello");
}

#[test]
fn a_compact_write_call_answers_in_the_compact_form() {
    let (_dir, root) = root();
    let args = json!({"description": "d", "workspace_root": root, "path": "a.txt", "content": "é".repeat(10), "compact_output": true});
    let mut got = execute(&call("Write", args)).unwrap();
    assert_eq!(
        take_details(&mut got),
        json!({"ok": true, "path": "a.txt", "raw_bytes": 20, "returned_bytes": 11,
            "saved_bytes": 9, "compressed": false, "written_bytes": 20})
    );
    assert_eq!(got, text("Write", "ok 20 a.txt", false));
    assert_eq!(
        std::fs::read(root.join("a.txt")).unwrap(),
        "é".repeat(10).as_bytes()
    );
}

#[test]
fn a_read_call_answers_with_hashed_lines_from_the_widened_range() {
    let (_dir, root) = root();
    std::fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    let args = json!({"description": "d", "workspace_root": root, "path": "a.txt", "offset": 5.0, "limit": 1});
    let mut got = execute(&call("Read", args)).unwrap();
    let want = format!("2:{}|two\n", line_hash(b"two"));
    assert_eq!(
        take_details(&mut got),
        json!({"ok": true, "path": "a.txt", "raw_bytes": 14, "returned_bytes": want.len(),
            "saved_bytes": 14_usize.saturating_sub(want.len()), "compressed": false, "offset": 5, "limit": 1})
    );
    assert_eq!(got, text("Read", &want, false));
}

#[test]
fn a_read_call_treats_a_negative_offset_as_the_start_of_the_file() {
    let (_dir, root) = root();
    std::fs::write(root.join("a.txt"), "one\n").unwrap();
    let args = json!({"description": "d", "workspace_root": root, "path": "a.txt", "offset": -3});
    let mut got = execute(&call("Read", args)).unwrap();
    let want = format!("1:{}|one\n", line_hash(b"one"));
    let details = take_details(&mut got);
    assert_eq!(details["offset"], 0);
    assert_eq!(details["limit"], 16 * 1024 * 1024);
    assert_eq!(got, text("Read", &want, false));
}

#[test]
fn a_read_call_on_an_image_answers_with_a_caption_and_the_base64_image() {
    let (_dir, root) = root();
    let png = b"\x89PNG\r\n\x1a\nrest";
    std::fs::write(root.join("i.png"), png).unwrap();
    let args = json!({"description": "d", "workspace_root": root, "path": "i.png"});
    let mut got = execute(&call("Read", args)).unwrap();
    assert!(!got.is_error);
    assert_eq!(
        take_details(&mut got),
        json!({"ok": true, "path": "i.png", "raw_bytes": 12, "media_type": "image/png"})
    );
    assert!(got.artifacts.is_empty());
    assert_eq!(
        got.parts,
        vec![
            ContentPart::Text(TextPart {
                text: "image i.png: image/png, 12 bytes".into()
            }),
            ContentPart::Image(ImagePart {
                data: "iVBORw0KGgpyZXN0".into(),
                media_type: "image/png".into()
            }),
        ]
    );
}

#[test]
fn a_failed_call_answers_with_the_zig_error_name() {
    let (_dir, root) = root();
    let cases = [
        ("Read", "not json".to_string(), "InvalidArgumentsJson"),
        ("Read", "[1]".to_string(), "InvalidArgumentsJson"),
        (
            "Read",
            json!({"workspace_root": root}).to_string(),
            "MissingRequiredArgument",
        ),
        (
            "Write",
            json!({"workspace_root": root, "path": "a", "content": 1}).to_string(),
            "InvalidArgumentType",
        ),
        (
            "Read",
            json!({"workspace_root": root, "path": "../x"}).to_string(),
            "PathEscapesWorkspace",
        ),
        (
            "Read",
            json!({"workspace_root": "rel", "path": "x"}).to_string(),
            "WorkspaceRootMustBeAbsolute",
        ),
        (
            "Read",
            json!({"workspace_root": root, "path": "missing"}).to_string(),
            "FileNotFound",
        ),
        (
            "Write",
            json!({"workspace_root": root, "path": "no/dir", "content": ""}).to_string(),
            "FileNotFound",
        ),
    ];
    for (name, arguments, error) in cases {
        let mut request = call(name, json!(null));
        request.arguments = arguments;
        let got = execute(&request).unwrap();
        let want = text(name, &format!("Tool execution failed: {error}"), true);
        assert_eq!(got, want, "{name} {}", request.arguments);
    }
}

#[test]
fn a_utf16_file_with_a_broken_surrogate_answers_with_the_zig_surrogate_error() {
    let (_dir, root) = root();
    let cases: [(&[u8], &str); 3] = [
        (b"\xff\xfeA\x00\x00\xd8", "DanglingSurrogateHalf"),
        (b"\xff\xfe\x00\xd8A\x00", "ExpectedSecondSurrogateHalf"),
        (b"\xfe\xff\xdc\x00\x00A", "UnexpectedSecondSurrogateHalf"),
    ];
    for (bytes, error) in cases {
        std::fs::write(root.join("u.txt"), bytes).unwrap();
        let args = json!({"workspace_root": root, "path": "u.txt"});
        let got = execute(&call("Read", args)).unwrap();
        let want = text("Read", &format!("Tool execution failed: {error}"), true);
        assert_eq!(got, want, "{bytes:?}");
    }
}

#[test]
fn a_failed_open_answers_with_the_name_zig_gives_its_errno() {
    let (_dir, root) = root();
    std::fs::write(root.join("f"), "x").unwrap();
    std::fs::create_dir(root.join("d")).unwrap();
    let long = "n".repeat(300);
    let cases = [
        (
            "Read",
            json!({"workspace_root": root, "path": long}),
            "NameTooLong",
        ),
        (
            "Read",
            json!({"workspace_root": root, "path": "f/x"}),
            "NotDir",
        ),
        (
            "Read",
            json!({"workspace_root": root, "path": "d"}),
            "IsDir",
        ),
        (
            "Write",
            json!({"workspace_root": root, "path": "d", "content": ""}),
            "IsDir",
        ),
    ];
    for (name, args, error) in cases {
        let got = execute(&call(name, args)).unwrap();
        let want = text(name, &format!("Tool execution failed: {error}"), true);
        assert_eq!(got, want, "{error}");
    }
}

#[test]
fn a_call_to_a_tool_this_crate_does_not_hold_is_left_to_the_caller() {
    assert_eq!(execute(&call("ShellJob", json!({}))), None);
}

#[test]
fn every_shipped_tool_declares_the_operation_the_permission_gate_judges_it_by() {
    let declared: Vec<_> = tools()
        .iter()
        .map(|tool| (tool.name.clone(), operation(&tool.name)))
        .collect();
    assert_eq!(
        declared,
        vec![
            ("Read".to_string(), Some(Operation::Read)),
            ("Edit".to_string(), Some(Operation::Write)),
            ("Write".to_string(), Some(Operation::Write)),
            ("Shell".to_string(), Some(Operation::Shell)),
        ]
    );
    assert_eq!(operation("read"), None);
}
