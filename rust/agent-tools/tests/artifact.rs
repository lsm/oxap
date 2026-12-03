#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use oxap_tools::artifact::{ArtifactInput, ArtifactStore, Error};
use serde_json::{json, Value};

const ABC_ID: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn index(root: &Path) -> Value {
    serde_json::from_slice(&fs::read(root.join("index.json")).unwrap()).unwrap()
}

fn zig_entry() -> Value {
    json!({
        "artifact_id": ABC_ID,
        "mime_type": "text/plain",
        "byte_size": 3,
        "sha256": ABC_ID,
        "created_at_ms": 1,
        "last_accessed_ms": 2
    })
}

#[test]
fn writes_zig_blob_index_and_reference() {
    let root = tempfile::tempdir().unwrap();
    let store = ArtifactStore::open(root.path()).unwrap();
    let result = store.write(ArtifactInput::new(b"abc")).unwrap();
    assert_eq!(result.artifact_id, ABC_ID);
    assert_eq!(result.uri, format!("makai-artifact://{ABC_ID}"));
    assert_eq!(result.sha256, ABC_ID);
    assert_eq!(result.byte_size, 3);
    assert_eq!(
        result.mime_type.as_deref(),
        Some("application/octet-stream")
    );
    assert_eq!(result.description, None);
    let blob = root.path().join(ABC_ID);
    assert_eq!(fs::read(&blob).unwrap(), b"abc");

    let rows = index(root.path());
    let created = rows[0]["created_at_ms"].as_i64().unwrap();
    assert!(created > 0);
    assert_eq!(
        rows,
        json!([{
            "artifact_id": ABC_ID,
            "mime_type": "application/octet-stream",
            "byte_size": 3,
            "sha256": ABC_ID,
            "created_at_ms": created,
            "last_accessed_ms": created
        }])
    );
    for path in [blob, root.path().join("index.json")] {
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}

#[test]
fn reopens_zig_index_updates_metadata_and_repairs_blobs() {
    let root = tempfile::tempdir().unwrap();
    let blob = root.path().join(ABC_ID);
    let mut entry = zig_entry();
    entry["description"] = json!(false);
    fs::write(root.path().join("index.json"), json!([entry]).to_string()).unwrap();

    for damaged in [b"bad".as_slice(), b"abc with extra bytes"] {
        fs::write(&blob, damaged).unwrap();
        let store = ArtifactStore::open(root.path()).unwrap();
        let result = store
            .write(ArtifactInput {
                content: b"abc",
                mime_type: "application/json",
                description: "replacement",
            })
            .unwrap();
        assert_eq!(result.artifact_id, ABC_ID);
        assert_eq!(result.mime_type.as_deref(), Some("application/json"));
        assert_eq!(result.description.as_deref(), Some("replacement"));
        assert_eq!(fs::read(&blob).unwrap(), b"abc");
        let rows = index(root.path());
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["created_at_ms"], 1);
        assert!(rows[0]["last_accessed_ms"].as_i64().unwrap() > 2);
        assert_eq!(rows[0]["mime_type"], "application/json");
        assert_eq!(rows[0]["description"], "replacement");
    }

    let store = ArtifactStore::open(root.path()).unwrap();
    let result = store.write(ArtifactInput::new(b"abc")).unwrap();
    assert_eq!(result.artifact_id, ABC_ID);
    assert_eq!(index(root.path())[0].get("description"), None);
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
}

#[test]
fn rejects_invalid_index_entries() {
    let root = tempfile::tempdir().unwrap();
    let entry = zig_entry();
    let mut bad_id = zig_entry();
    bad_id["artifact_id"] = json!(ABC_ID.to_uppercase());
    bad_id["sha256"] = bad_id["artifact_id"].clone();
    let mut bad_hash = zig_entry();
    bad_hash["sha256"] = json!("wrong");
    let mut bad_size = zig_entry();
    bad_size["byte_size"] = json!(u64::MAX);
    for bad in [
        json!([entry, entry]),
        json!([bad_id]),
        json!([bad_hash]),
        json!([bad_size]),
        json!({"entries": []}),
        json!([[ABC_ID, "text/plain", 3, ABC_ID, 1, 2, ""]]),
    ] {
        fs::write(root.path().join("index.json"), bad.to_string()).unwrap();
        assert!(matches!(
            ArtifactStore::open(root.path()),
            Err(Error::InvalidIndex)
        ));
    }
}

#[test]
fn failed_index_update_is_retriable() {
    let root = tempfile::tempdir().unwrap();
    let store = ArtifactStore::open(root.path()).unwrap();
    let temp_index = root.path().join("index.json.tmp");
    fs::create_dir(&temp_index).unwrap();
    assert!(store.write(ArtifactInput::new(b"abc")).is_err());
    assert!(!root.path().join(ABC_ID).exists());
    assert!(!root.path().join("index.json").exists());

    fs::remove_dir(&temp_index).unwrap();
    store.write(ArtifactInput::new(b"abc")).unwrap();
    let original = index(root.path());
    let updated = ArtifactInput {
        content: b"abc",
        mime_type: "text/plain",
        description: "new",
    };
    fs::create_dir(&temp_index).unwrap();
    assert!(store.write(updated).is_err());
    assert_eq!(index(root.path()), original);
    assert_eq!(fs::read(root.path().join(ABC_ID)).unwrap(), b"abc");

    fs::remove_dir(temp_index).unwrap();
    assert_eq!(
        store.write(updated).unwrap().description.as_deref(),
        Some("new")
    );
    let rows = index(root.path());
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["created_at_ms"], original[0]["created_at_ms"]);
    assert_eq!(rows[0]["description"], "new");
}
