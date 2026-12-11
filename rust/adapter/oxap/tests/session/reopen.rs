use oxap_adapter::Adapter as _;

use super::*;

fn reopening(id: &str) -> OpenRequest {
    OpenRequest {
        session_id: id.into(),
        reopen: true,
        ..opening()
    }
}

fn offers_reopen(adapter: &Adapter) -> Option<String> {
    let descriptor = block_on(adapter.probe()).unwrap();
    let support = descriptor
        .capabilities
        .features
        .get("session.open.reopen")?;
    Some(support.level.as_str().to_owned())
}

fn store(name: &str) -> std::path::PathBuf {
    let store = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _absent_on_a_first_run = std::fs::remove_dir_all(&store);
    store
}

#[test]
fn a_reopened_session_asks_the_model_with_the_history_it_saved_and_saves_it_once() {
    let store = store("reopen-history");
    let first = adapter(config(vec![calls("{}"), answers("done")])).with_session_store(&store);
    let session = open(&first);
    run(&first, session.as_ref(), "read it", "submit-1");
    block_on(session.close()).unwrap();

    let (config, asked) = recorded(vec![answers("again")]);
    let second = adapter(config).with_session_store(&store);
    assert_eq!(offers_reopen(&second).as_deref(), Some("emulated"));
    let reopened = block_on(second.open(reopening("session-1"))).unwrap();
    let recovery = block_on(reopened.state()).unwrap().recovery.unwrap();
    assert!(recovery.recovered);
    run(&second, reopened.as_ref(), "once more", "submit-2");

    let sent = asked.recv_timeout(WAIT).unwrap();
    assert_eq!(
        said(&sent),
        [
            "user: read it",
            "assistant: call Read",
            "tool: Read ran",
            "assistant: done",
            "user: once more"
        ]
    );
    block_on(reopened.close()).unwrap();
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    assert_eq!(text.matches(r#""text":"read it""#).count(), 1, "{text}");
    assert_eq!(text.matches(r#""text":"once more""#).count(), 1, "{text}");
}

#[test]
fn a_reopened_session_starts_from_its_last_compaction() {
    let store = store("reopen-compacted");
    let summary = answers("<summary>the session so far</summary>");
    let first = adapter(config(vec![calls("{}"), summary, answers("done")]));
    let first = first.with_session_store(&store);
    let policy = oxap_protocol::CompactionPolicy {
        kind: oxap_protocol::CompactionKind::TOKENS,
        share_percent: 0,
        tokens: 1,
    };
    let opening = OpenRequest {
        compaction_policy: Some(policy),
        ..opening()
    };
    let session = block_on(first.open(opening)).unwrap();
    run(&first, session.as_ref(), "use the tool", "submit-1");
    block_on(session.close()).unwrap();

    let (config, asked) = recorded(vec![answers("again")]);
    let second = adapter(config).with_session_store(&store);
    let reopened = block_on(second.open(reopening("session-1"))).unwrap();
    run(&second, reopened.as_ref(), "once more", "submit-2");

    let sent = said(&asked.recv_timeout(WAIT).unwrap());
    assert!(
        sent[0].starts_with("user: This conversation was compacted."),
        "{sent:?}"
    );
    assert!(sent[1].starts_with("assistant: Understood."), "{sent:?}");
    let resumed = format!("user: {}", oxap_agent::COMPACTED_REQUEST);
    assert_eq!(sent[2..], [&resumed, "assistant: done", "user: once more"]);
}

#[test]
fn a_reopen_of_a_session_the_store_does_not_hold_is_refused_and_none_is_offered_without_one() {
    let store = store("reopen-unknown");
    let saving = adapter(config(Vec::new())).with_session_store(&store);
    let refused = block_on(saving.open(reopening("never"))).err().unwrap();
    assert_eq!(refused, Error::UnknownSession("never".into()));
    assert_eq!(offers_reopen(&adapter(config(Vec::new()))), None);
}

#[test]
fn a_session_zig_saved_reopens_from_its_compaction_with_the_turns_after_it() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/zig-saved");
    let saved = std::env::var_os("OXAP_ZIG_SAVED_SESSIONS").map_or(fixture, Into::into);
    let store = store("reopen-zig-saved");
    std::fs::create_dir_all(&store).unwrap();
    for name in ["session-1.jsonl", "session-1.meta.json"] {
        std::fs::copy(saved.join(name), store.join(name)).unwrap();
    }
    let (config, asked) = recorded(vec![answers("again")]);
    let adapter = adapter(config).with_session_store(&store);
    let reopened = block_on(adapter.open(reopening("session-1"))).unwrap();
    run(&adapter, reopened.as_ref(), "once more", "submit-1");

    let sent = asked.recv_timeout(WAIT).unwrap();
    let said = said(&sent);
    assert!(
        said[0].starts_with("user: This conversation was compacted."),
        "{said:?}"
    );
    assert!(said[0].contains("synthetic first turn 1170"), "{said:?}");
    assert!(said[1].starts_with("assistant: Understood."), "{said:?}");
    let after = [
        "user: synthetic second turn 1170",
        "assistant: synthetic saved reply 1170",
        "user: once more",
    ];
    assert_eq!(said[2..], after);
    let LoopMessage::Assistant(reply) = &sent[3] else {
        panic!("{sent:?}")
    };
    assert_eq!(
        (reply.provider.as_str(), reply.model.as_str()),
        ("synthetic", "synthetic-model")
    );
}

#[test]
fn an_adopted_native_session_loads_and_keeps_saving_under_its_native_id() {
    let store = store("reopen-adopted");
    let first = adapter(config(vec![answers("done")])).with_session_store(&store);
    let session = open(&first);
    run(&first, session.as_ref(), "remember", "submit-1");
    block_on(session.close()).unwrap();

    let (config, asked) = recorded(vec![answers("again")]);
    let second = adapter(config).with_session_store(&store);
    let adopting = OpenRequest {
        reopen: true,
        adopted: true,
        native_session_id: "session-1".into(),
        session_id: "".into(),
        ..opening()
    };
    let adopted = block_on(second.open(adopting)).unwrap();
    assert_eq!(
        block_on(adopted.state()).unwrap().session_id.as_str(),
        "session-1"
    );
    run(&second, adopted.as_ref(), "and this", "submit-2");
    let sent = asked.recv_timeout(WAIT).unwrap();
    assert_eq!(
        said(&sent),
        ["user: remember", "assistant: done", "user: and this"]
    );
    block_on(adopted.close()).unwrap();
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    assert_eq!(text.matches(r#""text":"and this""#).count(), 1, "{text}");
}

#[test]
fn a_reopen_naming_no_session_is_refused_and_opens_no_saved_one() {
    let store = store("reopen-unnamed");
    let first = adapter(config(vec![answers("done")])).with_session_store(&store);
    let session = open(&first);
    run(&first, session.as_ref(), "remember", "submit-1");
    block_on(session.close()).unwrap();

    let unnamed = OpenRequest {
        session_id: "".into(),
        reopen: true,
        ..opening()
    };
    let refused = block_on(first.open(unnamed));
    let named = match refused {
        Err(Error::UnknownSession(named)) => named,
        other => panic!("{:?}", other.err()),
    };
    assert_eq!(named.as_str(), "");
}

#[test]
fn a_reopen_is_refused_while_earlier_writes_wait_on_a_held_file_and_loads_once_they_land() {
    let store = store("reopen-behind-held");
    let first = adapter(config(vec![answers("done")])).with_session_store(&store);
    let session = open(&first);
    run(&first, session.as_ref(), "remember", "submit-1");
    block_on(session.close()).unwrap();

    let second = adapter(config(vec![answers("later")])).with_session_store(&store);
    let held = std::fs::File::create(store.join("other.jsonl")).unwrap();
    held.lock().unwrap();
    let other = OpenRequest {
        session_id: "other".into(),
        ..opening()
    };
    let other = block_on(second.open(other)).unwrap();
    let mut asked = prompt("busy");
    asked.session_id = "other".into();
    let (_, mut stream) = submit(other.as_ref(), asked, "submit-2").unwrap();
    drain(&mut stream, WAIT);
    let behind = block_on(second.open(reopening("session-1")));
    assert!(
        matches!(behind, Err(Error::Harness(_))),
        "{:?}",
        behind.err()
    );
    held.unlock().unwrap();
    assert!(block_on(second.open(reopening("session-1"))).is_ok());
}

#[test]
fn a_fresh_open_under_the_id_of_a_saved_session_is_refused() {
    let store = store("reopen-fresh-over-saved");
    let first = adapter(config(vec![answers("done")])).with_session_store(&store);
    let session = open(&first);
    run(&first, session.as_ref(), "remember", "submit-1");
    block_on(session.close()).unwrap();

    let fresh = block_on(first.open(opening()));
    assert!(
        matches!(fresh, Err(Error::InvalidRequest)),
        "{:?}",
        fresh.err()
    );
    let saved = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    assert_eq!(saved.lines().count(), 3, "{saved}");
}

#[test]
fn a_session_that_never_ran_reopens_with_no_history_and_saves_its_first_turn() {
    let store = store("reopen-never-ran");
    let first = adapter(config(Vec::new())).with_session_store(&store);
    let session = open(&first);
    block_on(session.close()).unwrap();

    let (config, asked) = recorded(vec![answers("hello")]);
    let second = adapter(config).with_session_store(&store);
    let reopened = block_on(second.open(reopening("session-1"))).unwrap();
    assert!(
        block_on(reopened.state())
            .unwrap()
            .recovery
            .unwrap()
            .recovered
    );
    run(&second, reopened.as_ref(), "first words", "submit-1");
    assert_eq!(
        said(&asked.recv_timeout(WAIT).unwrap()),
        ["user: first words"]
    );
    block_on(reopened.close()).unwrap();
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    assert!(text.starts_with(r#"{"metadata":"#), "{text}");
    assert_eq!(text.matches(r#""text":"first words""#).count(), 1, "{text}");
}

#[test]
fn a_session_that_lost_its_transcript_is_not_reopened_as_one_that_never_ran() {
    let store = store("reopen-lost-transcript");
    let first = adapter(config(Vec::new())).with_session_store(&store);
    let session = open(&first);
    block_on(session.close()).unwrap();
    let transcript = store.join("session-1.jsonl");
    assert_eq!(std::fs::metadata(&transcript).unwrap().len(), 0);
    std::fs::remove_file(&transcript).unwrap();

    let second = adapter(config(Vec::new())).with_session_store(&store);
    let refused = block_on(second.open(reopening("session-1"))).err().unwrap();
    assert_eq!(refused, Error::UnknownSession("session-1".into()));
}
