#[cfg(unix)]
fn main() {
    use oxap_provider::{ContentPart, ToolCall};
    use oxap_tools::{jobs::Jobs, tool::execute_in};
    use serde_json::{json, Value};
    use std::path::PathBuf;

    let workspace = PathBuf::from(std::env::args_os().nth(1).expect("workspace path"));
    let jobs = Jobs::new();
    let call = |name: &str, arguments: Value| {
        let result = execute_in(
            &jobs,
            &ToolCall {
                id: format!("example-{name}"),
                name: name.into(),
                arguments: arguments.to_string(),
                thought_signature: None,
            },
        )
        .unwrap();
        assert!(!result.is_error, "{result:?}");
        assert!(result.artifacts.is_empty());
        let [ContentPart::Text(part)] = result.parts.as_slice() else {
            panic!("expected one text result");
        };
        (part.text.clone(), result.details)
    };

    let (started, details) = call(
        "Shell",
        json!({
            "description": "Start a background command",
            "workspace_root": workspace,
            "command": "echo ready; exec sleep 30",
            "run_in_background": true,
        }),
    );
    let details = details.expect("Shell details");
    let task = details["task_id"].as_str().unwrap();
    let path = details["output_path"].as_str().unwrap();
    assert_eq!(
        details,
        json!({"ok": true, "task_id": task, "output_path": path})
    );
    assert!(started.starts_with(&format!("started background job {task};")));
    assert!(started.contains(path));

    let query = |action: Value| {
        let mut arguments = json!({
            "description": "Inspect or stop the background command",
            "workspace_root": workspace,
            "path": path,
        });
        arguments
            .as_object_mut()
            .unwrap()
            .extend(action.as_object().unwrap().clone());
        let (text, details) = call("ShellJob", arguments);
        let details = details.expect("ShellJob details");
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), details);
        assert_eq!(details["task_id"], task);
        assert_eq!(details["output_path"], path);
        details
    };
    let running = query(json!({"wake_on": "^continue$"}));
    assert_eq!(running["status"], "running");
    assert_eq!(running["wake_rule_set"], true);
    let killed = query(json!({"kill": true}));
    assert_eq!(killed["status"], "killed");
    println!("Shell details: 3 fields; ShellJob details: 2 matching reports (running, killed)");
}

#[cfg(not(unix))]
fn main() {}
