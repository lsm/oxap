#[cfg(unix)]
fn main() {
    use oxap_provider::{ContentPart, ToolCall};
    use oxap_tools::registry::Registry;
    use serde_json::{json, Value};

    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path().canonicalize().unwrap();
    let mut registry = Registry::new();
    registry.register_defaults().unwrap();
    let invoke = |name: &str, mut arguments: Value| {
        arguments["workspace_root"] = json!(root);
        arguments["path"] = json!("note.txt");
        arguments["description"] = json!("Update a workspace note");
        let result = registry.resolve(name).unwrap().run(&ToolCall {
            id: format!("example:{name}"),
            name: name.into(),
            arguments: arguments.to_string(),
            thought_signature: None,
        });
        assert!(!result.is_error, "{result:?}");
        assert!(result.artifacts.is_empty());
        let [ContentPart::Text(part)] = result.parts.as_slice() else {
            panic!("expected one text result");
        };
        let details = result.details.expect("structured tool details");
        println!("{name}: {} | {details}", part.text);
        (part.text.clone(), details)
    };

    let (text, write) = invoke(
        "Write",
        json!({"content": "café\ncafé\n", "compact_output": true}),
    );
    assert_eq!(text, "ok 12 note.txt");
    assert_eq!(write["written_bytes"], 12);
    assert_eq!(write["returned_bytes"], text.len());
    assert_eq!(
        std::fs::read_to_string(root.join("note.txt")).unwrap(),
        "café\ncafé\n"
    );

    let (text, edit) = invoke(
        "Edit",
        json!({"operation": "find_replace", "find": "café", "replace": "tea"}),
    );
    assert_eq!(text, "edited note.txt: 2 replacement(s)");
    assert_eq!(edit["operation"], "find_replace");
    assert_eq!(edit["replacement_count"], 2);
    assert_eq!(edit["raw_bytes"], write["written_bytes"]);
    assert_eq!(edit["returned_bytes"], 8);
    assert_eq!(
        std::fs::read_to_string(root.join("note.txt")).unwrap(),
        "tea\ntea\n"
    );
}

#[cfg(not(unix))]
fn main() {}
