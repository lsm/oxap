use oxap_adapter::{Adapter as _, NativeReadRequest, TranscriptRequest};
use oxap_protocol::TranscriptLoadResponse;
use oxap_protocol::{ReasoningLevel, SessionSettingsUpdateRequest};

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
    assert_eq!(offered(&first).as_deref(), Some("native"));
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
    let reopening = OpenRequest {
        session_id: "session-1".into(),
        reopen: true,
        ..opening()
    };
    let reopened = block_on(adapter.open(reopening)).unwrap();
    let cursor = block_on(reopened.state()).unwrap().transcript_cursor;
    assert!(load(&adapter, "session-1", &cursor)
        .unwrap()
        .entries
        .is_empty());
    if let Some(zig) = std::env::var_os("OXAP_ZIG_CURSOR") {
        assert_eq!(Some(cursor.as_str()), zig.to_str());
    }
    if let Some(served) = std::env::var_os("OXAP_ZIG_TRANSCRIPT") {
        let served: Vec<Value> = serde_json::from_slice(&std::fs::read(served).unwrap()).unwrap();
        assert_eq!(entries, served);
    }
}

#[test]
fn an_unreadable_saved_session_fails_and_no_store_offers_a_loader_or_a_cursor() {
    let store = store("transcript-unreadable");
    std::fs::create_dir_all(store.join("broken.jsonl")).unwrap();
    let saving = adapter(config(Vec::new())).with_session_store(&store);
    assert!(load(&saving, "broken", "").is_err());
    let unsaved = adapter(config(Vec::new()));
    assert!(unsaved.transcript_loader().is_none());
    assert_eq!(offered(&unsaved), None);
    let session = open(&unsaved);
    assert_eq!(block_on(session.state()).unwrap().transcript_cursor, "");
}

#[test]
fn the_state_carries_a_cursor_after_the_newest_saved_entry_that_the_load_accepts() {
    let store = store("transcript-cursor");
    let adapter = adapter(config(vec![answers("first"), answers("second")]));
    let adapter = adapter.with_session_store(&store);
    let session = open(&adapter);
    let cursor = || block_on(session.state()).unwrap().transcript_cursor;
    let before = cursor();
    let nothing = load(&adapter, "session-1", &before).unwrap();
    assert!(nothing.entries.is_empty() && nothing.complete && nothing.gap.is_none());

    run(&adapter, session.as_ref(), "one", "submit-1");
    let after_one = cursor();
    assert_eq!(cursor(), after_one);
    let updater = session.settings_updater().unwrap();
    let (_, updated) = block_on(updater.update_settings(SessionSettingsUpdateRequest {
        session_id: "session-1".into(),
        reasoning_level: ReasoningLevel::XHIGH,
        ..SessionSettingsUpdateRequest::default()
    }))
    .unwrap();
    assert_eq!(updated.transcript_cursor, after_one);
    let first = load(&adapter, "session-1", &before).unwrap();
    assert_eq!((first.entries.len(), &first.next_cursor), (2, &after_one));

    run(&adapter, session.as_ref(), "two", "submit-2");
    let newer = listed(&load(&adapter, "session-1", &after_one).unwrap());
    let said: Vec<&Value> = newer
        .iter()
        .map(|entry| &entry["message"]["content"][0]["text"])
        .collect();
    assert_eq!(said, ["two", "second"]);
    let caught_up = load(&adapter, "session-1", &cursor()).unwrap();
    assert!(caught_up.entries.is_empty() && caught_up.complete && caught_up.gap.is_none());
}

#[test]
fn an_older_saved_session_replays_its_deltas_and_tool_executions_and_skips_an_invalid_utf8_line() {
    let lines: [&[u8]; 10] = [
        br#"{"metadata":{"session_id":"legacy"},"message":{"role":"user","text":"old prompt"}}"#,
        br#"{"event":{"type":"message_start","role":"assistant"}}"#,
        br#"{"event":{"type":"text_delta","delta":"streamed "}}"#,
        br#"{"event":{"type":"text_delta","delta":"reply"}}"#,
        br#"{"event":{"type":"message_end","role":"assistant","at_ms":7}}"#,
        br#"{"event":{"type":"message_end","role":"assistant","tool_call_id":"call-1","tool_name":"Read","args_json":"{\"path\":\"a\"}"}}"#,
        br#"{"event":{"type":"tool_execution_end","tool_call_id":"call-1","tool_name":"Read","result_json":"fallback"}}"#,
        br#"{"event":{"type":"message_end","role":"tool_result","tool_call_id":"call-1","tool_name":"Read","content_json":"[{\"type\":\"text\",\"text\":\"rich\"}]","at_ms":9}}"#,
        b"{\"event\":{\"type\":\"message_end\",\"role\":\"user\",\"text\":\"\xff\"}}",
        br#"{"event":{"type":"message_end","role":"user","text":"after the bad line","at_ms":11}}"#,
    ];
    let mut offsets = Vec::new();
    let mut file = Vec::new();
    for line in lines {
        offsets.push(file.len());
        file.extend_from_slice(line);
        file.push(b'\n');
    }
    let store = store("transcript-legacy");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("legacy.jsonl"), file).unwrap();
    let adapter = adapter(config(Vec::new())).with_session_store(&store);

    let entries = listed(&load(&adapter, "legacy", "").unwrap());
    let ids: Vec<Value> = entries
        .iter()
        .map(|entry| entry["entry_id"].clone())
        .collect();
    let expected: Vec<Value> = [0, 4, 5, 6, 9]
        .map(|line| json!(format!("e{}", offsets[line])))
        .into();
    assert_eq!(ids, expected);
    let content = |index: usize| &entries[index]["message"]["content"];
    assert_eq!(content(0), &json!([{"type": "text", "text": "old prompt"}]));
    assert_eq!(
        content(1),
        &json!([{"type": "text", "text": "streamed reply"}])
    );
    assert_eq!(entries[1]["at_ms"], 7);
    assert_eq!(content(2)[0]["tool_call_id"], "call-1");
    assert_eq!(content(2)[0]["arguments_json"], json!({"path": "a"}));
    assert_eq!(entries[3]["message"]["role"], "tool");
    assert_eq!(content(3)[0]["result"], "rich");
    assert_eq!(
        content(4),
        &json!([{"type": "text", "text": "after the bad line"}])
    );

    let reader = adapter.native_reader().unwrap();
    let request = NativeReadRequest {
        native_id: "legacy".into(),
        max_turns: 10,
        ..NativeReadRequest::default()
    };
    let turns = block_on(reader.native_read(request)).unwrap();
    let spoken: Vec<(&str, &str)> = turns
        .iter()
        .map(|turn| (turn.role.as_str(), turn.text.as_str()))
        .collect();
    let expected = [
        ("user", "old prompt"),
        ("assistant", "streamed reply"),
        ("user", "after the bad line"),
    ];
    assert_eq!(spoken, expected);
}
