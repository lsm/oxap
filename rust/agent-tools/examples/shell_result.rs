#[cfg(unix)]
fn main() {
    use oxap_provider::{ContentPart, ToolCall};
    use oxap_tools::registry::Registry;
    use serde_json::json;

    let [workspace, command]: [String; 2] = std::env::args()
        .skip(1)
        .collect::<Vec<_>>()
        .try_into()
        .expect("usage: shell_result WORKSPACE COMMAND");
    let mut registry = Registry::new();
    registry.register_defaults().unwrap();
    let result = registry.resolve("Shell").unwrap().run(&ToolCall {
        id: "example:1".into(),
        name: "Shell".into(),
        arguments: json!({
            "description": "Inspect result metadata",
            "workspace_root": workspace,
            "command": command,
        })
        .to_string(),
        thought_signature: None,
    });
    let [ContentPart::Text(part)] = result.parts.as_slice() else {
        panic!("expected one text result");
    };
    println!(
        "{}",
        json!({
            "text": part.text,
            "is_error": result.is_error,
            "details": result.details,
            "artifacts": result.artifacts,
        })
    );
}

#[cfg(not(unix))]
fn main() {}
