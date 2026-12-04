#[cfg(unix)]
fn main() {
    use oxap_provider::{ContentPart, ToolCall};
    use oxap_tools::artifact::ArtifactStore;
    use oxap_tools::tool::execute_with_artifact_store;
    use serde_json::json;

    let state = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path().canonicalize().unwrap();
    let store_root = state.path().join("store");
    std::env::set_current_dir(state.path()).unwrap();

    let store = ArtifactStore::open(&store_root).unwrap();
    let invoke = |tool: &str, input| {
        let mut arguments = json!({"description": "Inspect saved output", "workspace_root": root});
        arguments.as_object_mut().unwrap().extend(input);
        let result = execute_with_artifact_store(
            &ToolCall {
                id: "example:1".into(),
                name: tool.into(),
                arguments: arguments.to_string(),
                thought_signature: None,
            },
            &store,
        )
        .unwrap();
        assert!(!result.is_error, "{result:?}");
        result
    };

    let shell = |command: &str| invoke("Shell", [("command".into(), json!(command))]);
    let inline = shell("printf small");
    assert!(inline.artifacts.is_empty());
    let shell_spill = shell("head -c 40000 /dev/zero | tr '\\000' a; printf warning >&2");
    let shell_bytes = format!("stdout:\n{}\nstderr:\nwarning", "a".repeat(40000));

    std::fs::write(root.join("input.txt"), "line\n").unwrap();
    let inline = invoke("Read", [("path".into(), json!("input.txt"))]);
    assert!(inline.artifacts.is_empty());
    let [ContentPart::Text(line)] = inline.parts.as_slice() else {
        panic!("expected a text line");
    };
    let suffix = line.text.strip_prefix("1:").unwrap();
    let read_bytes: String = (1..=3000).map(|line| format!("{line}:{suffix}")).collect();
    std::fs::write(root.join("input.txt"), "line\n".repeat(3000)).unwrap();
    let read_spill = invoke("Read", [("path".into(), json!("input.txt"))]);

    drop(store);
    let store = ArtifactStore::open(&store_root).unwrap();
    for (result, expected) in [(shell_spill, shell_bytes), (read_spill, read_bytes)] {
        let [reference] = result.artifacts.as_slice() else {
            panic!("expected one artifact");
        };
        let uri = reference.uri.as_deref().unwrap();
        assert_eq!(uri, format!("makai-artifact://{}", reference.artifact_id));
        assert_eq!(
            Some(reference.artifact_id.as_str()),
            reference.sha256.as_deref()
        );
        assert_eq!(reference.mime_type.as_deref(), Some("text/plain"));
        assert_eq!(reference.byte_size, Some(expected.len() as u64));
        let retrieved = store.read(&reference.artifact_id).unwrap();
        assert_eq!(retrieved.content, expected.as_bytes());
        assert_eq!(
            reference.description,
            Some(format!("{}:example:1", result.tool_name))
        );
        let details = result.details.unwrap();
        assert_eq!(details["artifact_path"], uri);
        assert_eq!(details["compressed"], true);
        let [ContentPart::Text(summary)] = result.parts.as_slice() else {
            panic!("expected a text summary");
        };
        assert!(summary.text.contains(uri));
        println!(
            "{} artifacts=1, recovered bytes={}",
            result.tool_name,
            retrieved.content.len()
        );
    }
    assert!(!state.path().join(".oxap/tool-artifacts").exists());
    println!("inline artifacts=0, fallback files=0");
}

#[cfg(not(unix))]
fn main() {}
