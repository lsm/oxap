use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use oxap_provider::{AssistantBlock, AssistantMessage, Model, TextPart};

use super::*;

fn said(record: &Value) -> String {
    let event = &record["event"];
    match event["type"].as_str().unwrap() {
        "message_end" => format!("{}: {}", event["role"].as_str().unwrap(), event["text"]),
        other => format!("{other}: {}", event["reason"]),
    }
}

fn content(record: &Value) -> Value {
    serde_json::from_str(record["event"]["content_json"].as_str().unwrap()).unwrap()
}

#[test]
fn a_saved_session_appends_each_message_once_in_the_record_shape_zig_reads() {
    let store = Path::new(env!("CARGO_TARGET_TMPDIR")).join("saved-sessions");
    let _absent_on_a_first_run = std::fs::remove_dir_all(&store);
    let adapter = adapter(config(vec![calls("{}"), answers("done"), answers("again")]));
    let adapter = adapter.with_session_store(&store);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "read it", "submit-1");
    run(&adapter, session.as_ref(), "once more", "submit-2");

    block_on(session.close()).unwrap();
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    let first =
        r#"{"metadata":{"session_id":"session-1","model":"m","provider":"local","last_active":"#;
    assert!(text.starts_with(first), "{text}");
    let user = r#"},"event":{"type":"message_end","role":"user","text":"read it","content_json":"#;
    assert!(text.lines().next().unwrap().contains(user), "{text}");
    let saved: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let ended = r#"agent_end: "completed""#;
    let expected = [
        r#"user: "read it""#,
        r#"assistant: """#,
        r#"tool_result: "Read ran""#,
        r#"assistant: "done""#,
        ended,
        r#"user: "once more""#,
        r#"assistant: "again""#,
        ended,
    ];
    assert_eq!(saved.iter().map(said).collect::<Vec<_>>(), expected);
    let metadata = &saved[0]["metadata"];
    assert_eq!(
        (
            &metadata["session_id"],
            &metadata["model"],
            &metadata["provider"]
        ),
        (&json!("session-1"), &json!("m"), &json!("local"))
    );
    assert!(saved[1..]
        .iter()
        .all(|record| record.get("metadata").is_none()));
    assert!(saved[0]["event"]["at_ms"].as_i64().unwrap() > 0);

    let call = content(&saved[1]);
    assert_eq!(
        call,
        json!([{"type": "tool_call", "id": "call-1", "name": "Read", "arguments_json": "{}"}])
    );
    assert_eq!(saved[1]["event"]["stop_reason"], "tool_use");
    assert_eq!(
        content(&saved[2]),
        json!([{"type": "text", "text": "Read ran"}])
    );
    assert_eq!(saved[2]["event"]["tool_call_id"], "call-1");

    let index: Value =
        serde_json::from_slice(&std::fs::read(store.join("session-1.meta.json")).unwrap()).unwrap();
    assert_eq!(
        (&index["session_id"], &index["model"], &index["provider"]),
        (&json!("session-1"), &json!("m"), &json!("local"))
    );
    assert!(index["last_active"].as_i64().unwrap() > 0);
    let first = saved[0]["metadata"]["last_active"].as_i64();
    assert!(index["created_at"].as_i64() <= first);
    assert!(index["last_active"].as_i64() >= index["created_at"].as_i64());
    for file in ["session-1.jsonl", "session-1.meta.json"] {
        let mode = std::fs::metadata(store.join(file))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "{file}");
    }
}

fn store(name: &str) -> std::path::PathBuf {
    let store = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _absent_on_a_first_run = std::fs::remove_dir_all(&store);
    store
}

fn index(store: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(store.join("session-1.meta.json")).unwrap()).unwrap()
}

#[test]
fn a_compaction_is_saved_where_zig_looks_for_it_and_counts_no_transcript() {
    let store = store("saved-compaction");
    let summary = answers("<summary>the session so far</summary>");
    let adapter = adapter(config(vec![calls("{}"), summary, answers("done")]));
    let adapter = adapter.with_session_store(&store);
    let policy = oxap_protocol::CompactionPolicy {
        kind: oxap_protocol::CompactionKind::TOKENS,
        share_percent: 0,
        tokens: 1,
    };
    let opening = OpenRequest {
        compaction_policy: Some(policy),
        ..opening()
    };
    let session = block_on(adapter.open(opening)).unwrap();
    run(&adapter, session.as_ref(), "use the tool", "submit-1");

    block_on(session.close()).unwrap();
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    let marker = r#""event":{"type":"compaction_end","outcome":"completed","in_run":true,"text":"This conversation was compacted."#;
    let at = text.find(marker).unwrap_or_else(|| panic!("{text}"));
    let offset = text[..at].rfind('\n').unwrap() + 1;
    assert!(text[offset..].starts_with(r#"{"metadata":{"session_id":"session-1""#));
    let index = index(&store);
    assert_eq!(index["compaction_offset"], offset);
    assert_eq!(index["compactions"], 0);
}

#[test]
fn a_record_over_zigs_budget_is_left_out_and_later_ones_are_saved() {
    let store = store("saved-oversized");
    let adapter = adapter(config(vec![answers("big"), answers("small")]));
    let adapter = adapter.with_session_store(&store);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), &"x".repeat(400_000), "submit-1");
    run(&adapter, session.as_ref(), "short", "submit-2");

    block_on(session.close()).unwrap();
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    let saved: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let said: Vec<String> = saved.iter().map(said).collect();
    let ended = r#"agent_end: "completed""#;
    assert_eq!(
        said,
        [
            r#"assistant: "big""#,
            ended,
            r#"user: "short""#,
            r#"assistant: "small""#,
            ended
        ]
    );
}

#[test]
fn a_session_id_that_is_not_a_file_name_is_refused_when_sessions_are_saved() {
    let store = store("saved-unsafe");
    std::fs::create_dir_all(store.join("nested")).unwrap();
    let adapter = adapter(config(vec![answers("done")]));
    for id in ["../escaped", "project/session", "a\\b", "a\nb", "a\0b"] {
        let opening = OpenRequest {
            session_id: id.into(),
            ..opening()
        };
        let saving = adapter.clone().with_session_store(store.join("nested"));
        let refused = block_on(saving.open(opening.clone())).err();
        assert!(matches!(refused, Some(Error::InvalidRequest)), "{id:?}");
        assert!(block_on(adapter.open(opening)).is_ok(), "{id:?}");
    }
    assert!(!store.join("escaped.jsonl").exists());
    assert_eq!(std::fs::read_dir(store.join("nested")).unwrap().count(), 0);
}

#[test]
fn an_open_naming_no_session_is_saved_under_the_id_it_is_given_unless_that_cannot_be_stored() {
    let store = store("saved-generated");
    let unnamed = OpenRequest {
        session_id: "".into(),
        ..opening()
    };
    let named = |id: &'static str| {
        let runtime = oxap_adapter::runtime::Runtime::default().with_ids(move |_| id.into());
        let adapter = adapter(config(vec![answers("done")])).with_runtime(runtime);
        adapter.with_session_store(&store)
    };
    let refused = block_on(named("a/b").open(unnamed.clone())).err();
    assert!(matches!(refused, Some(Error::InvalidRequest)));
    let adapter = named("generated-1");
    let session = block_on(adapter.open(unnamed)).unwrap();
    let request = MessageSubmitRequest {
        session_id: "generated-1".into(),
        ..prompt("hi")
    };
    let (_, mut stream) = submit(session.as_ref(), request, "submit-1").unwrap();
    drain(&mut stream, WAIT);
    block_on(session.close()).unwrap();
    let text = std::fs::read_to_string(store.join("generated-1.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 3, "{text}");
}

#[test]
fn a_model_switched_within_a_run_is_saved_with_the_reply_it_wrote() {
    let store = store("saved-switched");
    let switched = Model {
        id: "n".into(),
        api: "openai-completions".into(),
        provider: "other".into(),
        ..Model::default()
    };
    let reply = AssistantMessage {
        provider: "other".into(),
        model: "n".into(),
        ..message(
            StopReason::Stop,
            vec![AssistantBlock::Text(TextPart {
                text: "done".into(),
            })],
        )
    };
    let mut config = config(vec![
        calls("{}"),
        Turn::Reply(vec![Event::Done { message: reply }]),
    ]);
    config.next_model = Some(Arc::new(move || Some(switched.clone())));
    let adapter = adapter(config).with_session_store(&store);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "read it", "submit-1");

    block_on(session.close()).unwrap();
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    let authors: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter_map(|record| record.get("metadata").cloned())
        .map(|metadata| json!([metadata["model"], metadata["provider"]]))
        .collect();
    assert_eq!(
        authors,
        [json!(["m", "local"]), json!(["n", "other"])],
        "{text}"
    );
    let index = index(&store);
    assert_eq!(
        (&index["model"], &index["provider"]),
        (&json!("n"), &json!("other"))
    );
}

#[test]
fn an_index_is_staged_in_a_file_of_its_own_and_never_through_one_left_in_the_store() {
    let store = store("saved-staged");
    std::fs::create_dir_all(&store).unwrap();
    let outside = store.with_file_name("saved-staged-outside");
    std::fs::write(&outside, "left alone").unwrap();
    std::os::unix::fs::symlink(&outside, store.join("session-1.meta.json.tmp")).unwrap();
    let adapter = adapter(config(vec![answers("done")])).with_session_store(&store);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "hi", "submit-1");

    block_on(session.close()).unwrap();
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "left alone");
    std::fs::remove_file(&outside).unwrap();
    assert_eq!(index(&store)["model"], "m");
    let staged: Vec<_> = std::fs::read_dir(&store)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".tmp") && name != "session-1.meta.json.tmp")
        .collect();
    assert!(staged.is_empty(), "{staged:?}");
}

#[test]
fn an_index_that_cannot_be_read_is_left_as_it_is_and_messages_are_still_saved() {
    let store = store("saved-unreadable");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("session-1.meta.json"), "{\"title\":").unwrap();
    let adapter = adapter(config(vec![answers("done")])).with_session_store(&store);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "hi", "submit-1");

    block_on(session.close()).unwrap();
    let index = std::fs::read_to_string(store.join("session-1.meta.json")).unwrap();
    assert_eq!(index, "{\"title\":");
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 3, "{text}");
}

#[test]
fn a_run_whose_loop_dies_is_saved_as_ended_in_error() {
    let store = store("saved-dead-loop");
    let adapter = adapter(config(vec![calls("{}")])).with_session_store(&store);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "read it", "submit-1");

    block_on(session.close()).unwrap();
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!(said(&last), r#"agent_end: "error""#, "{text}");
}

#[test]
fn a_record_is_kept_or_left_out_at_the_same_size_zig_keeps_or_leaves_it() {
    let store = store("saved-at-budget");
    let adapter = adapter(config(vec![answers("kept"), answers("over")]));
    let adapter = adapter.with_session_store(&store);
    let session = open(&adapter);
    let at_budget = "x".repeat(349_511);
    run(&adapter, session.as_ref(), &at_budget, "submit-1");
    run(&adapter, session.as_ref(), &"x".repeat(349_512), "submit-2");

    block_on(session.close()).unwrap();
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    let saved: Vec<Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let roles: Vec<String> = saved
        .iter()
        .map(|record| record["event"]["role"].as_str().unwrap_or("end").to_owned())
        .collect();
    assert_eq!(roles, ["user", "assistant", "end", "assistant", "end"]);
    assert_eq!(saved[0]["event"]["text"], at_budget);
}

#[test]
fn a_requested_compaction_is_saved_as_zig_saves_one_outside_a_run() {
    let store = store("saved-requested-compaction");
    let summary = answers("<summary>the session so far</summary>");
    let adapter = adapter(config(vec![answers("noted"), summary, answers("again")]));
    let adapter = adapter.with_session_store(&store);
    let session = open(&adapter);
    run(
        &adapter,
        session.as_ref(),
        "remember the parser",
        "submit-1",
    );
    let compactor = session.compactor().unwrap();
    let request = oxap_adapter::CompactRequest {
        request: oxap_protocol::SessionCompactRequest {
            session_id: "session-1".into(),
            ..oxap_protocol::SessionCompactRequest::default()
        },
        envelope_id: "compact-1".into(),
    };
    let (_, mut stream) = block_on(compactor.compact(request)).unwrap();
    drain(&mut stream, WAIT);
    run(&adapter, session.as_ref(), "and now", "submit-2");

    block_on(session.close()).unwrap();
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    let marker = r#""event":{"type":"compaction_end","outcome":"completed","text":"This conversation was compacted."#;
    let at = text.find(marker).unwrap_or_else(|| panic!("{text}"));
    let offset = text[..at].rfind('\n').unwrap() + 1;
    assert!(text[offset..].starts_with(r#"{"metadata":{"session_id":"session-1""#));
    assert_eq!(index(&store)["compaction_offset"], offset);
    let after: Vec<String> = text[offset..]
        .lines()
        .skip(1)
        .map(|line| said(&serde_json::from_str(line).unwrap()))
        .collect();
    let ended = r#"agent_end: "completed""#;
    assert_eq!(
        after,
        [r#"user: "and now""#, r#"assistant: "again""#, ended]
    );
}

#[test]
fn a_dropped_session_waits_for_the_turns_it_queued() {
    let store = store("saved-dropped-session");
    std::fs::create_dir_all(&store).unwrap();
    let held = std::fs::File::create(store.join("session-1.jsonl")).unwrap();
    held.lock().unwrap();
    let adapter = adapter(config(vec![answers("done")])).with_session_store(&store);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "go", "submit-1");
    let dropping = std::thread::spawn(move || drop(session));
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!dropping.is_finished());
    held.unlock().unwrap();

    dropping.join().unwrap();
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 3, "{text}");
}

#[test]
fn a_close_and_a_read_stop_waiting_on_a_held_session_file_and_its_records_land_once_it_is_let_go() {
    let store = store("saved-close-held");
    std::fs::create_dir_all(&store).unwrap();
    let held = std::fs::File::create(store.join("session-1.jsonl")).unwrap();
    held.lock().unwrap();
    let adapter = adapter(config(vec![answers("done")])).with_session_store(&store);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "go", "submit-1");
    let read = oxap_adapter::NativeReadRequest {
        native_id: "session-1".into(),
        max_turns: 10,
        ..Default::default()
    };
    let reading = adapter.clone();
    let asked = read.clone();
    let waited = std::thread::spawn(move || {
        block_on(session.close()).unwrap();
        let reader = reading.native_reader().unwrap();
        block_on(reader.native_read(asked)).unwrap().len()
    });
    let started = std::time::Instant::now();
    while !waited.is_finished() && started.elapsed() < std::time::Duration::from_secs(20) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(waited.is_finished());
    assert_eq!(waited.join().unwrap(), 0);
    held.unlock().unwrap();

    let reader = adapter.native_reader().unwrap();
    assert_eq!(block_on(reader.native_read(read)).unwrap().len(), 2);
}

#[test]
fn a_long_streamed_reply_ends_while_the_session_file_is_held() {
    let store = store("saved-streamed-held");
    std::fs::create_dir_all(&store).unwrap();
    let held = std::fs::File::create(store.join("session-1.jsonl")).unwrap();
    held.lock().unwrap();
    let mut streamed: Vec<_> = (0..300).map(|_| says("x")).collect();
    streamed.push(done(StopReason::Stop, "done"));
    let adapter = adapter(config(vec![Turn::Reply(streamed)])).with_session_store(&store);
    let session = open(&adapter);
    let running = adapter.clone();
    let ran = std::thread::spawn(move || {
        run(&running, session.as_ref(), "go", "submit-1");
        session
    });
    let started = std::time::Instant::now();
    while !ran.is_finished() && started.elapsed() < std::time::Duration::from_secs(20) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(ran.is_finished());
    held.unlock().unwrap();
    let session = ran.join().unwrap();
    block_on(session.close()).unwrap();
}

#[test]
fn a_closed_session_drops_without_waiting_on_a_held_file_again() {
    let store = store("saved-closed-dropped");
    std::fs::create_dir_all(&store).unwrap();
    let held = std::fs::File::create(store.join("session-1.jsonl")).unwrap();
    held.lock().unwrap();
    let adapter = adapter(config(vec![answers("done")])).with_session_store(&store);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "go", "submit-1");
    block_on(session.close()).unwrap();
    let dropping = std::time::Instant::now();
    drop(session);
    let waited = dropping.elapsed();
    held.unlock().unwrap();
    assert!(waited < std::time::Duration::from_secs(1), "{waited:?}");
}

#[test]
fn a_run_ends_while_another_writer_holds_the_session_file_and_is_saved_once_it_lets_go() {
    let store = store("saved-held");
    std::fs::create_dir_all(&store).unwrap();
    let held = std::fs::File::create(store.join("session-1.jsonl")).unwrap();
    held.lock().unwrap();
    let adapter = adapter(config(vec![answers("done")])).with_session_store(&store);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "go", "submit-1");
    held.unlock().unwrap();

    block_on(session.close()).unwrap();
    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 3, "{text}");
}

#[test]
fn an_input_the_model_never_fit_is_left_out_and_any_other_failure_keeps_it() {
    let not_kept = "the new input did not fit the model's context window and was not kept";
    let cases = [
        ("saved-dropped", "prompt is too long".to_string(), false),
        ("saved-quoted", format!("provider said: {not_kept}"), true),
        ("saved-refused", "invalid api key".to_string(), true),
    ];
    for (name, reason, kept) in cases {
        let store = store(name);
        let refused = Turn::Reply(vec![Event::Error { reason }]);
        let adapter = adapter(config(vec![refused, answers("small")]));
        let adapter = adapter.with_session_store(&store);
        let session = open(&adapter);
        run(&adapter, session.as_ref(), "oversized", "submit-1");
        run(&adapter, session.as_ref(), "short", "submit-2");
        block_on(session.close()).unwrap();

        let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
        let said: Vec<String> = text
            .lines()
            .map(|line| said(&serde_json::from_str(line).unwrap()))
            .collect();
        assert_eq!(
            said.contains(&r#"user: "oversized""#.to_string()),
            kept,
            "{name}: {said:?}"
        );
        let last_input = said.iter().rfind(|line| line.starts_with("user:"));
        assert_eq!(last_input.unwrap(), r#"user: "short""#);
    }
}

#[test]
fn a_reply_without_output_is_saved_when_the_index_cannot_be_read() {
    let store = store("saved-unreadable-quiet");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("session-1.meta.json"), "{\"title\":").unwrap();
    let quiet = Turn::Reply(vec![done(StopReason::Stop, "done")]);
    let adapter = adapter(config(vec![quiet])).with_session_store(&store);
    let session = open(&adapter);
    run(&adapter, session.as_ref(), "hi", "submit-1");
    block_on(session.close()).unwrap();

    let text = std::fs::read_to_string(store.join("session-1.jsonl")).unwrap();
    let said: Vec<String> = text
        .lines()
        .map(|line| said(&serde_json::from_str(line).unwrap()))
        .collect();
    let ended = r#"agent_end: "completed""#;
    assert_eq!(said, [r#"user: "hi""#, r#"assistant: "done""#, ended]);
}
