#![cfg(unix)]

use oxap_provider::{ContentPart, ToolCall};
use oxap_tools::{registry::Registry, text::line_hash, tool::execute};
use serde_json::json;

#[test]
fn oversized_hashed_read_results_can_be_recovered_from_the_returned_artifact() {
    let state = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    std::env::set_current_dir(state.path()).unwrap();
    let root = workspace.path().canonicalize().unwrap();
    let hash = line_hash(b"line");
    let input = "line\n".repeat(3000);
    let full: String = (1..=3000)
        .map(|line| format!("{line}:{hash}|line\n"))
        .collect();
    std::fs::write(root.join("sample.txt"), &input).unwrap();
    let call = ToolCall {
        id: "read:1".into(),
        name: "Read".into(),
        arguments: json!({"workspace_root": root, "path": "sample.txt"}).to_string(),
        thought_signature: None,
    };
    let mut registry = Registry::new();
    registry.register_defaults().unwrap();
    let registered = registry.resolve("Read").unwrap();
    let uri = ".oxap/tool-artifacts/Read_read_1.txt";

    for result in [execute(&call).unwrap(), registered.run(&call)] {
        assert!(!result.is_error, "{result:?}");
        let [ContentPart::Text(part)] = &result.parts[..] else {
            panic!("expected one text part");
        };
        assert_eq!(
            serde_json::to_value(&result.artifacts).unwrap(),
            json!([{"artifact_id": "Read:read:1", "uri": uri, "byte_size": full.len()}])
        );
        let details = result.details.unwrap();
        assert_eq!(details["artifact_path"], uri);
        assert_eq!(details["compressed"], true);
        assert_eq!(details["raw_bytes"], full.len());
        assert_eq!(details["returned_bytes"], part.text.len());
        assert_eq!(details["saved_bytes"], full.len() - part.text.len());
        assert_eq!(details["details"]["path"], "sample.txt");
        assert_eq!(details["details"]["raw_bytes"], input.len());
        assert_eq!(details["details"]["returned_bytes"], full.len());
        assert_eq!(details["details"]["compressed"], false);
        assert!(part.text.starts_with(&format!("1:{hash}|line\n")));
        assert!(part.text.ends_with(&format!("3000:{hash}|line\n")));
        assert_eq!(std::fs::read_to_string(uri).unwrap(), full);
    }
}
