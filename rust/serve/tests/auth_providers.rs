use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

fn providers(home: &Path, fixture: Option<&str>, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_oxap-rust-hub"));
    command
        .args(["auth", "providers"])
        .args(args)
        .env_clear()
        .env("HOME", home)
        .stdin(Stdio::null());
    if let Some(fixture) = fixture {
        command.env("OXAP_TEST_FIXTURE_PROVIDER", fixture);
    }
    command.output().unwrap()
}

fn catalog_rows() -> Vec<Value> {
    let catalog: Value =
        serde_json::from_str(include_str!("../../../providers/catalog.json")).unwrap();
    catalog["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|provider| {
            let id = provider["id"].as_str().unwrap();
            let name = provider["display_name"].as_str().unwrap_or(id);
            json!({"id": id, "name": name})
        })
        .collect()
}

#[test]
fn text_lists_every_catalog_id_in_order() {
    let home = tempfile::tempdir().unwrap();
    let output = providers(home.path(), Some("0"), &[]);
    assert_eq!(output.status.code(), Some(0), "{:?}", output);
    assert!(output.stderr.is_empty());
    let expected: String = catalog_rows()
        .iter()
        .map(|row| format!("{}\n", row["id"].as_str().unwrap()))
        .collect();
    assert_eq!(output.stdout, expected.as_bytes());
    assert!(!home.path().join(".oxap").exists());
}

#[test]
fn json_lists_ids_and_names_and_appends_the_fixture_only_on_opt_in() {
    let home = tempfile::tempdir().unwrap();
    let mut expected = catalog_rows();
    for fixture in [None, Some("TrUe")] {
        if fixture.is_some() {
            expected.push(json!({"id": "test-fixture", "name": "Test Fixture (CI)"}));
        }
        let output = providers(home.path(), fixture, &["--json"]);
        assert_eq!(output.status.code(), Some(0), "{:?}", output);
        assert!(output.stderr.is_empty());
        assert_eq!(
            output.stdout.split_inclusive(|byte| *byte == b'\n').count(),
            1
        );
        assert_eq!(output.stdout.last(), Some(&b'\n'));
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value, json!({"type": "providers", "providers": expected}));
    }
    assert!(!home.path().join(".oxap").exists());
}

#[test]
fn unexpected_arguments_return_usage() {
    let home = tempfile::tempdir().unwrap();
    for args in [["--json", "--json"].as_slice(), ["--unknown"].as_slice()] {
        let output = providers(home.path(), None, args);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("auth providers [--json]"));
        assert!(stderr.ends_with("error: InvalidArgument\n"));
    }
}
