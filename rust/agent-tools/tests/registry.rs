#![cfg(unix)]

use oxap_provider::{ContentPart, TextPart, ToolCall};
use oxap_tools::{
    permission::{resolve_operation, Decision, Engine, Operation},
    registry::{default_tools, Error, Registry},
};
use serde_json::json;

fn defaults() -> Registry {
    let mut registry = Registry::new();
    registry.register_defaults().unwrap();
    registry
}

#[test]
fn the_defaults_register_resolve_and_list_in_zig_order() {
    let registry = defaults();
    let names: Vec<_> = registry.list().iter().map(|tool| tool.name()).collect();
    assert_eq!(names, ["Shell", "Read", "Edit", "Write"]);
    for name in names {
        assert_eq!(registry.resolve(name).unwrap().name(), name);
    }
    assert!(registry.resolve("ShellJob").is_none());
    assert!(registry
        .list()
        .iter()
        .all(|tool| tool.short_description.is_some()));
}

#[test]
fn registering_a_taken_name_is_refused_and_replacing_it_keeps_one_entry() {
    let mut registry = defaults();
    let shell = registry.resolve("Shell").unwrap().clone();
    assert_eq!(registry.register(shell.clone()), Err(Error::DuplicateTool));
    let replacement = oxap_tools::registry::AgentTool {
        label: "Replacement Shell".into(),
        ..shell
    };
    registry.replace_or_register(replacement);
    assert_eq!(
        registry.resolve("Shell").unwrap().label,
        "Replacement Shell"
    );
    assert_eq!(registry.list().len(), 4);
}

#[test]
fn the_model_sees_the_short_description_and_the_full_schema() {
    let registry = defaults();
    let read = registry.resolve("Read").unwrap().to_tool();
    assert_eq!(read.name, "Read");
    assert_eq!(read.description, "Read file with line hashes.");
    assert_eq!(
        read.parameters["required"],
        json!(["description", "workspace_root", "path"])
    );
    let shell = registry.resolve("Shell").unwrap().to_tool();
    assert_eq!(
        shell.description,
        "Run shell command; past 20 KiB, shows head and tail and saves the rest."
    );
}

#[test]
fn every_default_declares_the_operation_its_permission_rule_reads() {
    let declared: Vec<_> = default_tools()
        .iter()
        .map(|tool| (tool.name().to_owned(), tool.operation))
        .collect();
    assert_eq!(
        declared,
        [
            ("Shell".to_owned(), Operation::Shell),
            ("Read".to_owned(), Operation::Read),
            ("Edit".to_owned(), Operation::Write),
            ("Write".to_owned(), Operation::Write),
        ]
    );
    for (name, operation) in declared {
        assert_eq!(resolve_operation(operation, &name), operation);
    }
    let engine = Engine::new("/workspace");
    let read = defaults().resolve("Read").unwrap().operation;
    let inside = r#"{"description":"d","workspace_root":"/workspace","path":"src/main.zig"}"#;
    let outside = r#"{"description":"d","workspace_root":"/workspace","path":"/etc/passwd"}"#;
    assert_eq!(engine.evaluate_tool(read, "Read", inside), Decision::Allow);
    assert_eq!(engine.evaluate_tool(read, "Read", outside), Decision::Deny);
}

#[test]
fn a_resolved_tool_runs_its_call() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let call = ToolCall {
        id: "call-1".into(),
        name: "Write".into(),
        arguments:
            json!({"description": "d", "workspace_root": root, "path": "a.txt", "content": "hello"})
                .to_string(),
        thought_signature: None,
    };
    let result = defaults().resolve("Write").unwrap().run(&call);
    assert!(!result.is_error);
    assert_eq!(
        result.parts,
        [ContentPart::Text(TextPart {
            text: "wrote 5 bytes to a.txt".into()
        })]
    );
    assert_eq!(std::fs::read(root.join("a.txt")).unwrap(), b"hello");
}
