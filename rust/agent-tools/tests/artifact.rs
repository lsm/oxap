#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use oxap_tools::artifact::{ArtifactInput, ArtifactStore, Error, EvictionPolicy, ListFilter};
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

#[test]
fn reads_verified_bytes_and_persists_access_time() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("index.json"),
        json!([zig_entry()]).to_string(),
    )
    .unwrap();
    let blob = root.path().join(ABC_ID);
    let store = ArtifactStore::open(root.path()).unwrap();

    assert!(matches!(
        store.read("../index.json"),
        Err(Error::ArtifactNotFound)
    ));
    assert!(matches!(store.read(ABC_ID), Err(Error::ArtifactNotFound)));
    for damaged in [b"ab".as_slice(), b"bad", b"abcd", b"abc with extra bytes"] {
        fs::write(&blob, damaged).unwrap();
        assert!(matches!(store.read(ABC_ID), Err(Error::ArtifactCorrupt)));
    }
    assert_eq!(index(root.path()), json!([zig_entry()]));

    fs::write(&blob, b"abc").unwrap();
    let temp_index = root.path().join("index.json.tmp");
    fs::create_dir(&temp_index).unwrap();
    let read = store.read(ABC_ID).unwrap();
    assert_eq!(read.content, b"abc");
    assert_eq!(read.reference.artifact_id, ABC_ID);
    assert_eq!(read.reference.uri, format!("makai-artifact://{ABC_ID}"));
    assert_eq!(read.reference.mime_type.as_deref(), Some("text/plain"));
    assert_eq!(read.reference.sha256, ABC_ID);
    assert_eq!(read.reference.byte_size, 3);
    assert_eq!(read.reference.description, None);
    assert!(store.list(ListFilter::default()).unwrap()[0].last_accessed_ms > 2);
    assert_eq!(index(root.path()), json!([zig_entry()]));

    fs::remove_dir(temp_index).unwrap();
    store.read(ABC_ID).unwrap();
    let reopened = ArtifactStore::open(root.path()).unwrap();
    let rows = reopened.list(ListFilter::default()).unwrap();
    assert_eq!(rows[0].created_at_ms, 1);
    assert!(rows[0].last_accessed_ms > 2);
}

#[test]
fn lists_artifacts_in_index_order_with_optional_filters() {
    let root = tempfile::tempdir().unwrap();
    let store = ArtifactStore::open(root.path()).unwrap();
    let first = store
        .write(ArtifactInput {
            content: b"abc",
            mime_type: "text/plain",
            description: "first",
        })
        .unwrap();
    let second = store.write(ArtifactInput::new(b"")).unwrap();
    let third = store
        .write(ArtifactInput {
            content: b"x",
            mime_type: "text/plain",
            description: "",
        })
        .unwrap();
    assert!(store.read(&second.artifact_id).unwrap().content.is_empty());

    let all = store.list(ListFilter::default()).unwrap();
    assert_eq!(
        all.iter().map(|row| &row.artifact_id).collect::<Vec<_>>(),
        [&first.artifact_id, &second.artifact_id, &third.artifact_id]
    );
    let text = store
        .list(ListFilter {
            mime_type: Some("text/plain"),
            ..ListFilter::default()
        })
        .unwrap();
    assert_eq!(text.len(), 2);
    assert_eq!(text[0].description, "first");
    assert_eq!(text[1].artifact_id, third.artifact_id);
    let prefix = &second.artifact_id[..8];
    for (mime_type, count) in [
        (None, 1),
        (Some("application/octet-stream"), 1),
        (Some("text/plain"), 0),
        (Some("Application/Octet-Stream"), 0),
    ] {
        let rows = store
            .list(ListFilter {
                mime_type,
                artifact_id_prefix: Some(prefix),
            })
            .unwrap();
        assert_eq!(rows.len(), count);
        if let Some(row) = rows.first() {
            assert_eq!(row.artifact_id, second.artifact_id);
            assert_eq!(row.byte_size, 0);
            assert_eq!(row.sha256, second.sha256);
            assert!(row.description.is_empty());
        }
    }
}

fn seed(root: &Path, artifacts: &[(&[u8], i64)]) -> Vec<String> {
    let store = ArtifactStore::open(root).unwrap();
    let mut rows = Vec::new();
    let mut ids = Vec::new();
    for (content, _) in artifacts {
        ids.push(
            store
                .write(ArtifactInput::new(content))
                .unwrap()
                .artifact_id,
        );
    }
    for (mut row, (_, accessed)) in store
        .list(ListFilter::default())
        .unwrap()
        .into_iter()
        .zip(artifacts)
    {
        row.last_accessed_ms = *accessed;
        rows.push(row);
    }
    fs::write(root.join("index.json"), serde_json::to_vec(&rows).unwrap()).unwrap();
    ids
}

#[test]
fn applies_age_before_size_and_keeps_index_order() {
    let root = tempfile::tempdir().unwrap();
    let ids = seed(
        root.path(),
        &[(b"111", 20), (b"22", 19), (b"333", 20), (b"4", 40)],
    );
    let store = ArtifactStore::open(root.path()).unwrap();
    store
        .evict(EvictionPolicy {
            older_than_ms: Some(10),
            now_ms: Some(30),
            max_total_bytes: Some(4),
        })
        .unwrap();
    let rows = ArtifactStore::open(root.path())
        .unwrap()
        .list(ListFilter::default())
        .unwrap();
    assert_eq!(
        [&rows[0].artifact_id, &rows[1].artifact_id],
        [&ids[2], &ids[3]]
    );
    assert_eq!(rows.len(), 2);
    for id in &ids[..2] {
        assert!(!root.path().join(id).exists());
        assert!(matches!(store.read(id), Err(Error::ArtifactNotFound)));
    }
    assert_eq!(store.read(&ids[2]).unwrap().content, b"333");
}

#[test]
fn handles_negative_age_and_timestamp_boundaries() {
    let root = tempfile::tempdir().unwrap();
    let ids = seed(root.path(), &[(b"abc", i64::MIN), (b"x", i64::MAX)]);
    let store = ArtifactStore::open(root.path()).unwrap();
    store
        .evict(EvictionPolicy {
            older_than_ms: Some(-1),
            now_ms: Some(i64::MAX),
            ..EvictionPolicy::default()
        })
        .unwrap();
    assert_eq!(store.list(ListFilter::default()).unwrap().len(), 2);
    store
        .evict(EvictionPolicy {
            older_than_ms: Some(1),
            now_ms: Some(i64::MIN),
            ..EvictionPolicy::default()
        })
        .unwrap();
    assert!(matches!(store.read(&ids[0]), Err(Error::ArtifactNotFound)));
    assert_eq!(store.read(&ids[1]).unwrap().content, b"x");
}

#[test]
fn failed_eviction_preserves_rows_and_blobs_until_retry() {
    let root = tempfile::tempdir().unwrap();
    let ids = seed(root.path(), &[(b"abc", 1), (b"x", 2)]);
    let store = ArtifactStore::open(root.path()).unwrap();
    let original = index(root.path());
    let blocked = root.path().join("index.json.tmp");
    fs::create_dir(&blocked).unwrap();
    let policy = EvictionPolicy {
        max_total_bytes: Some(1),
        ..EvictionPolicy::default()
    };

    assert!(store.evict(policy).is_err());
    assert_eq!(store.list(ListFilter::default()).unwrap().len(), 2);
    assert_eq!(index(root.path()), original);
    assert_eq!(fs::read(root.path().join(&ids[0])).unwrap(), b"abc");

    fs::remove_dir(blocked).unwrap();
    fs::remove_file(root.path().join(&ids[0])).unwrap();
    store.evict(policy).unwrap();
    assert_eq!(index(root.path()), json!([original[1]]));
}

#[test]
fn configured_limit_applies_on_open_and_write() {
    let root = tempfile::tempdir().unwrap();
    let ids = seed(root.path(), &[(b"12345", 1), (b"abcde", 2)]);
    let store = ArtifactStore::open_with_limit(root.path(), Some(5)).unwrap();
    assert!(!root.path().join(&ids[0]).exists());
    assert!(matches!(
        store.write(ArtifactInput::new(b"123456")),
        Err(Error::ArtifactTooLarge)
    ));
    assert_eq!(
        store.list(ListFilter::default()).unwrap()[0].artifact_id,
        ids[1]
    );

    let new = store.write(ArtifactInput::new(b"abc")).unwrap();
    assert!(!root.path().join(&ids[1]).exists());
    let reopened = ArtifactStore::open(root.path()).unwrap();
    assert_eq!(reopened.read(&new.artifact_id).unwrap().content, b"abc");
    assert_eq!(reopened.list(ListFilter::default()).unwrap().len(), 1);
}
