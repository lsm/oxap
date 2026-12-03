#[cfg(unix)]
fn main() {
    use oxap_provider::{ContentPart, ToolCall};
    use oxap_tools::registry::Registry;
    use serde_json::json;
    use std::fs;

    let state = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path().canonicalize().unwrap();
    std::env::set_current_dir(state.path()).unwrap();

    let mut registry = Registry::new();
    registry.register_defaults().unwrap();
    let read = registry.resolve("Read").unwrap();
    let invoke = |path: &str| {
        let result = read.run(&ToolCall {
            id: "example:1".into(),
            name: "Read".into(),
            arguments: json!({
                "description": "Inspect Read result metadata",
                "workspace_root": root,
                "path": path,
            })
            .to_string(),
            thought_signature: None,
        });
        assert!(!result.is_error, "{result:?}");
        let [ContentPart::Text(part)] = result.parts.as_slice() else {
            panic!("expected one text result");
        };
        (part.text.clone(), result.details.unwrap(), result.artifacts)
    };

    fs::write(root.join("single.txt"), "line\n").unwrap();
    let (inline, details, artifacts) = invoke("single.txt");
    assert_eq!(details["raw_bytes"], 5);
    assert_eq!(details["returned_bytes"], inline.len());
    assert_eq!(details["compressed"], false);
    assert!(artifacts.is_empty());

    fs::write(root.join("large.txt"), "line\n".repeat(3000)).unwrap();
    let (summary, details, artifacts) = invoke("large.txt");
    let [artifact] = artifacts.as_slice() else {
        panic!("expected one Read artifact");
    };
    let uri = artifact.uri.as_deref().unwrap();
    assert_eq!(uri, details["artifact_path"]);
    assert_eq!(details["compressed"], true);
    assert!(summary.contains("lines omitted."));
    let full = fs::read_to_string(uri).unwrap();
    let suffix = inline.strip_prefix("1:").unwrap();
    let expected: String = (1..=3000).map(|line| format!("{line}:{suffix}")).collect();
    assert_eq!(full, expected);
    assert_eq!(artifact.byte_size, Some(full.len() as u64));
    println!(
        "inline artifacts=0, Read spill artifacts=1, recovered bytes={}",
        full.len()
    );
}

#[cfg(not(unix))]
fn main() {}
