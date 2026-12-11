use oxap_adapter::{Adapter as _, NativeReadRequest, NativeTurn};

use super::*;

fn store(name: &str) -> std::path::PathBuf {
    let store = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _absent_on_a_first_run = std::fs::remove_dir_all(&store);
    store
}

fn turns(adapter: &Adapter, id: &str, max_turns: usize) -> Vec<NativeTurn> {
    let reader = adapter.native_reader().expect("a store offers a read");
    let request = NativeReadRequest {
        native_id: id.into(),
        max_turns,
        ..NativeReadRequest::default()
    };
    block_on(reader.native_read(request)).unwrap()
}

fn spoken(turns: &[NativeTurn]) -> Vec<String> {
    let line = |turn: &NativeTurn| format!("{}: {}", turn.role, turn.text);
    turns.iter().map(line).collect()
}

#[test]
fn a_saved_session_reads_back_each_prompt_and_the_last_reply_before_the_next() {
    let store = store("turns-saved");
    let script = vec![calls("{}"), answers("done"), answers("again")];
    let first = adapter(config(script)).with_session_store(&store);
    let session = open(&first);
    assert_eq!(session.native_session_id().as_deref(), Some("session-1"));
    run(&first, session.as_ref(), "read it", "submit-1");
    run(&first, session.as_ref(), "once more", "submit-2");
    block_on(session.close()).unwrap();

    let later = adapter(config(Vec::new())).with_session_store(&store);
    let read = turns(&later, "session-1", 10);
    let expected = [
        "user: read it",
        "assistant: done",
        "user: once more",
        "assistant: again",
    ];
    assert_eq!(spoken(&read), expected);
    assert!(read.iter().all(|turn| turn.at_ms > 0), "{read:?}");
    assert_eq!(spoken(&turns(&later, "session-1", 2)), expected[..2]);
    assert_eq!(turns(&later, "never", 10), []);
}

#[test]
fn a_session_without_a_store_offers_no_read_and_names_no_native_session() {
    let unsaved = adapter(config(Vec::new()));
    assert!(unsaved.native_reader().is_none());
    assert_eq!(open(&unsaved).native_session_id(), None);
}

#[test]
fn a_compacted_session_reads_back_the_turns_before_its_compaction_and_not_the_summary() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/zig-saved");
    let saved = std::env::var_os("OXAP_ZIG_SAVED_SESSIONS").map_or(fixture, Into::into);
    let store = store("turns-zig-saved");
    std::fs::create_dir_all(&store).unwrap();
    for name in ["session-1.jsonl", "session-1.meta.json"] {
        std::fs::copy(saved.join(name), store.join(name)).unwrap();
    }
    let adapter = adapter(config(Vec::new())).with_session_store(&store);
    assert_eq!(
        spoken(&turns(&adapter, "session-1", 10)),
        [
            "user: synthetic first turn 1170",
            "assistant: synthetic saved reply 1170",
            "user: synthetic second turn 1170",
            "assistant: synthetic saved reply 1170",
        ]
    );
}
