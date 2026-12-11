use oxap_adapter::{Adapter as _, TranscriptRequest};
use oxap_protocol::TranscriptLoadResponse;

use super::*;

fn store(name: &str) -> std::path::PathBuf {
    let store = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _absent_on_a_first_run = std::fs::remove_dir_all(&store);
    store
}

fn load(adapter: &Adapter, id: &str, cursor: &str) -> Result<TranscriptLoadResponse, Error> {
    let loader = adapter
        .transcript_loader()
        .expect("a store offers a transcript");
    let request = TranscriptRequest {
        native_id: id.into(),
        cursor: cursor.into(),
        limit: 100,
        ..TranscriptRequest::default()
    };
    block_on(loader.transcript_load(request))
}

fn listed(page: &TranscriptLoadResponse) -> Vec<Value> {
    let entry = |entry| serde_json::to_value(entry).unwrap();
    page.entries.iter().map(entry).collect()
}

fn offered(adapter: &Adapter) -> Option<String> {
    let descriptor = block_on(adapter.probe()).unwrap();
    let support = descriptor.capabilities.features.get("transcript.load")?;
    Some(support.level.as_str().to_owned())
}

#[test]
fn a_saved_session_loads_every_message_with_its_tool_call_and_result_as_parts() {
    let store = store("transcript-saved");
    let first = adapter(config(vec![calls(r#"{"path":"a"}"#), answers("done")]));
    let first = first.with_session_store(&store);
    assert_eq!(offered(&first), None);
    let session = open(&first);
    run(&first, session.as_ref(), "read it", "submit-1");
    block_on(session.close()).unwrap();

    let page = load(&first, "session-1", "").unwrap();
    assert!(page.complete && page.gap.is_none());
    let entries = listed(&page);
    let roles: Vec<&Value> = entries
        .iter()
        .map(|entry| &entry["message"]["role"])
        .collect();
    assert_eq!(roles, ["user", "assistant", "tool", "assistant"]);
    assert!(
        entries
            .iter()
            .all(|entry| entry["at_ms"].as_i64() > Some(0)),
        "{entries:?}"
    );
    assert_eq!(
        entries[0]["message"]["content"],
        json!([{"type": "text", "text": "read it"}])
    );
    let call = &entries[1]["message"]["content"][0];
    assert_eq!(call["type"], "tool_call");
    assert_eq!(call["tool_call_id"], "call-1");
    assert_eq!(call["arguments_json"], json!({"path": "a"}));
    let result = &entries[2]["message"]["content"][0];
    assert_eq!(
        (&result["type"], &result["tool_call_id"]),
        (&json!("tool_result"), &json!("call-1"))
    );
    assert_eq!(result["result"], "Read ran");

    let caught_up = load(&first, "session-1", &page.next_cursor).unwrap();
    assert!(caught_up.entries.is_empty() && caught_up.complete);
    assert!(load(&first, "never", "").unwrap().entries.is_empty());
}

#[test]
fn a_session_zig_saved_loads_its_compaction_between_the_messages_in_file_order() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/zig-saved");
    let saved = std::env::var_os("OXAP_ZIG_SAVED_SESSIONS").map_or(fixture, Into::into);
    let store = store("transcript-zig-saved");
    std::fs::create_dir_all(&store).unwrap();
    for name in ["session-1.jsonl", "session-1.meta.json"] {
        std::fs::copy(saved.join(name), store.join(name)).unwrap();
    }
    let adapter = adapter(config(Vec::new())).with_session_store(&store);
    let entries = listed(&load(&adapter, "session-1", "").unwrap());
    let kinds: Vec<&Value> = entries.iter().map(|entry| &entry["kind"]).collect();
    assert_eq!(
        kinds,
        ["message", "message", "compaction", "message", "message"]
    );
    let summary = entries[2]["compaction"]["summary"].as_str().unwrap();
    assert!(
        summary.starts_with("synthetic first turn 1170"),
        "{summary}"
    );
    assert_eq!(
        entries[3]["message"]["content"][0]["text"],
        "synthetic second turn 1170"
    );
    if let Some(served) = std::env::var_os("OXAP_ZIG_TRANSCRIPT") {
        let served: Vec<Value> = serde_json::from_slice(&std::fs::read(served).unwrap()).unwrap();
        let mut unkeyed = entries.clone();
        unkeyed.iter_mut().for_each(|entry| {
            entry.as_object_mut().unwrap().remove("entry_id");
        });
        assert_eq!(unkeyed, served);
    }
}

#[test]
fn an_unreadable_saved_session_fails_and_no_store_has_no_loader() {
    let store = store("transcript-unreadable");
    std::fs::create_dir_all(store.join("broken.jsonl")).unwrap();
    let saving = adapter(config(Vec::new())).with_session_store(&store);
    assert!(load(&saving, "broken", "").is_err());
    let unsaved = adapter(config(Vec::new()));
    assert!(unsaved.transcript_loader().is_none());
    assert_eq!(offered(&unsaved), None);
}
