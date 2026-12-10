#![cfg(unix)]

use std::{
    fs,
    path::Path,
    task::{Context, Poll},
    thread,
    time::{Duration, Instant},
};

use futures::{executor::block_on, FutureExt, StreamExt};
use oxap_adapter::{
    testkit::RunTrace, Adapter as _, Error, InteractionResolution, OpenRequest, ReplayGap,
    ResumeRequest, SubmitRequest, CONTROL_UNSATISFIABLE,
};
use oxap_adapter_claude::{adapter::pin, Adapter, AuthMode, Config, Header, Provider, ToolPosture};
use oxap_protocol::{
    CompactionKind, CompactionPolicy, ContentPart, ContentPartType, Envelope, InputAnswer, Message,
    MessageContent, MessageRole, MessageSubmitRequest, ReasoningLevel, RequestedDeliveryMode,
    SessionSettingsUpdateRequest, ToolsListRequest, UserInputRequestedPayload,
    UserInputResolveRequest, FEATURE_DELIVERY_BTW, FEATURE_DELIVERY_QUEUE, FEATURE_DELIVERY_STEER,
    FEATURE_INSTRUCTIONS, FEATURE_MODEL_SELECTION, FEATURE_OPEN_REOPEN, FEATURE_STRUCTURED_OUTPUT,
    FEATURE_TOOLS_LIST, FEATURE_TOOL_SELECTION,
};
use serde_json::{json, Value};

fn fixture(mode: &str) -> (Adapter, tempfile::TempDir, Vec<Value>) {
    let (config, directory, frames) = fixture_config(mode);
    (Adapter::new(config).unwrap(), directory, frames)
}

fn fixture_config(mode: &str) -> (Config, tempfile::TempDir, Vec<Value>) {
    let directory = tempfile::tempdir().unwrap();
    let peer = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/session_open_peer.py");
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(&pin().corpus);
    let corpus = corpus.join(match mode {
        mode if mode.starts_with("reopen-") => "session-reopen/native.jsonl",
        "catalog" => "tools-catalog-sources/native.jsonl",
        "run-streaming" | "run-buffered" => "streaming-provenance/native.jsonl",
        "run-settlement" => "settlement-statuses/native.jsonl",
        "run-process-exit" => "process-exit/native.jsonl",
        "run-malformed" => "malformed-stdout/native.jsonl",
        mode if mode.starts_with("run-children") => "background-children/native.jsonl",
        mode if mode.starts_with("run-compaction") => "compaction/native.jsonl",
        "run-queued-continuation" => "queued-continuation/native.jsonl",
        mode if mode.starts_with("run-permission") => "permission-gates/native.jsonl",
        mode if mode.starts_with("run-selection-") => "permission-gates/native.jsonl",
        mode if mode.starts_with("run-tools") => "tool-lifecycle/native.jsonl",
        mode if mode.starts_with("run-interrupt-") => "interrupt-cancel/native.jsonl",
        "run-hygiene" | "run-native-wins" | "run-native-buffered" | "run-aborted" => {
            "hygiene-recovery/native.jsonl"
        }
        mode if mode.starts_with("admission-") => "admission-corroboration/native.jsonl",
        _ => "initialize-lifecycle/native.jsonl",
    });
    let frames = fs::read_to_string(&corpus)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let config = Config {
        executable: Some(peer.display().to_string()),
        tools: ToolPosture::Unrestricted,
        model: Some(
            if mode.starts_with("admission-") || mode.starts_with("run-") {
                "claude-test"
            } else {
                "configured-model"
            }
            .into(),
        ),
        working_directory: Some(directory.path().display().to_string()),
        environment: vec![
            format!("PATH={}", std::env::var("PATH").unwrap()),
            format!("HOME={}", directory.path().display()),
            "NODE_ENV=test".into(),
            format!("FIXTURE={}", corpus.display()),
            format!("MODE={mode}"),
        ],
        ..Default::default()
    };
    (config, directory, frames)
}

fn open_fixture(mode: &str) {
    let (adapter, directory, _) = fixture(mode);
    let reasoning = if mode == "plain" {
        ReasoningLevel::default()
    } else {
        ReasoningLevel::HIGH
    };
    let request = OpenRequest {
        session_id: "session".into(),
        reasoning_level: reasoning.clone(),
        ..Default::default()
    };
    let opened = block_on(adapter.open(request));
    if mode.ends_with("-refusal") {
        let error = opened.err().unwrap().to_string();
        let exchange = if mode == "initialize-refusal" {
            "initialize exchange"
        } else {
            "apply_flag_settings"
        };
        assert!(
            error.contains(exchange) && error.contains("fixture refusal"),
            "{error}"
        );
    } else {
        let session = opened.unwrap();
        let state = block_on(session.state()).unwrap();
        assert_eq!(state.session_id.as_str(), "session");
        assert_eq!(state.status.as_str(), "idle");
        assert_eq!(state.current_model_id, "claude-sonnet-4-5");
        assert_eq!(state.reasoning_level, reasoning);
        assert!(state.updated_at_ms > 0);
        let binding = session.native_session_id().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(state.metadata["claude_native_session_id"].get())
                .unwrap(),
            json!(binding)
        );
        assert_eq!(
            fs::read_to_string(directory.path().join("binding")).unwrap(),
            binding
        );
        block_on(session.close()).unwrap();
        block_on(session.close()).unwrap();
        assert!(matches!(
            block_on(session.state()),
            Err(Error::SessionClosed)
        ));
    }
    assert!(directory.path().join("eof").is_file());
    println!("PASS {mode}: recorded exchanges and gateway EOF");
}

#[test]
fn opens_and_closes_the_corpus_gateway() {
    for mode in [
        "plain",
        "settings",
        "initialize-refusal",
        "settings-refusal",
    ] {
        open_fixture(mode);
    }
    println!("4/4 Claude startup cases passed");
}

fn reopen_case() -> (String, Value) {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(&pin().corpus)
        .join("session-reopen");
    let case: Value =
        serde_json::from_str(&fs::read_to_string(corpus.join("case.json")).unwrap()).unwrap();
    let expected =
        serde_json::from_str(&fs::read_to_string(corpus.join("expected-oxap.json")).unwrap())
            .unwrap();
    (
        case["identity_map"]["native_session_id"]
            .as_str()
            .unwrap()
            .into(),
        expected,
    )
}

fn reopen_request(binding: String) -> OpenRequest {
    OpenRequest {
        session_id: "recovered-session".into(),
        reopen: true,
        native_session_id: binding,
        ..Default::default()
    }
}

#[test]
fn claude_reopen_restores_the_bound_conversation_and_loader_settings() {
    let (id, expected) = reopen_case();
    for (mode, level, kind, tokens) in [
        ("reopen-corpus", "", "auto", 0),
        ("reopen-off", "high", "off", 0),
        ("reopen-tokens", "", "tokens", 120_000),
    ] {
        let (adapter, directory, _) = fixture(mode);
        let mut request = reopen_request(id.clone());
        if mode == "reopen-off" {
            request.reasoning_level = ReasoningLevel::MAX;
        }
        let session = block_on(adapter.open(request)).unwrap();
        let state = block_on(session.state()).unwrap();
        assert_eq!(state.session_id.as_str(), "recovered-session");
        assert_eq!(state.status.as_str(), "idle");
        assert!(state.active_runs.is_empty());
        assert!(state.active_run_id.is_none());
        assert_eq!(state.current_model_id, expected["current_model_id"]);
        assert_eq!(state.reasoning_level.as_str(), level);
        assert_eq!(
            serde_json::to_value(state.recovery).unwrap(),
            expected["recovery"]
        );
        let compaction = state.compaction_policy.unwrap();
        assert_eq!(compaction.kind.as_str(), kind);
        assert_eq!(compaction.tokens, tokens);
        assert_eq!(session.native_session_id().as_deref(), Some(id.as_str()));
        assert_eq!(
            state.metadata["claude_native_session_id"].get(),
            json!(id).to_string()
        );
        assert_eq!(
            fs::read_to_string(directory.path().join("binding")).unwrap(),
            id
        );
        assert!(matches!(
            block_on(session.resume(ResumeRequest {
                run_id: "prior-run".into(),
                ..Default::default()
            })),
            Err(Error::RunNotFound)
        ));
        block_on(session.close()).unwrap();
        assert!(directory.path().join("eof").is_file());
        println!("PASS {mode}: bound conversation, idle settings, empty replay, and EOF");
    }
}

fn assert_unsatisfiable_reopen(error: Error) {
    let Error::UnsupportedControl(refusal) = error else {
        panic!("expected a typed reopen refusal, got {error}");
    };
    assert_eq!(refusal.feature, FEATURE_OPEN_REOPEN);
    assert_eq!(refusal.reason, CONTROL_UNSATISFIABLE);
}

#[test]
fn claude_reopen_refuses_bad_bindings_and_native_load_errors() {
    let (id, _) = reopen_case();
    for binding in ["", "bad-binding"] {
        let (adapter, directory, _) = fixture("reopen-corpus");
        let request = reopen_request(binding.into());
        assert_unsatisfiable_reopen(block_on(adapter.open(request)).err().unwrap());
        assert!(!directory.path().join("binding").exists());
    }
    let (adapter, directory, _) = fixture("reopen-load-refused");
    let error = block_on(adapter.open(reopen_request(id))).err().unwrap();
    assert!(error.to_string().contains("fixture refusal"), "{error}");
    assert_unsatisfiable_reopen(error);
    assert!(directory.path().join("eof").is_file());
    println!("PASS missing and invalid bindings refused before spawn, and native refusal closed the child");
}

#[test]
fn claude_reopen_rejects_settings_failures_and_wrong_native_binding() {
    let (id, _) = reopen_case();
    for (mode, diagnostic) in [
        ("reopen-settings-refused", "fixture refusal"),
        ("reopen-malformed", "decode control response"),
        ("reopen-no-model", "no applied model"),
        (
            "reopen-wrong-binding",
            "resume selected a different session",
        ),
    ] {
        let (adapter, directory, _) = fixture(mode);
        let error = block_on(adapter.open(reopen_request(id.clone())))
            .err()
            .unwrap();
        assert!(error.to_string().contains(diagnostic), "{mode}: {error}");
        assert!(directory.path().join("eof").is_file());
        println!("PASS {mode}: no recovered session and child observed EOF");
    }
}

#[test]
fn configured_provider_reaches_the_cli_peer() {
    let (mut config, directory, _) = fixture_config("provider");
    config.environment.extend([
        "ANTHROPIC_BASE_URL=https://old.example".into(),
        "ANTHROPIC_CUSTOM_HEADERS=X-Host: first".into(),
    ]);
    config.provider = Some(Provider {
        base_url: "http://127.0.0.1:1/gateway".into(),
        auth: AuthMode::None,
        secret: String::new(),
    });
    config.headers = [("X-Trace", "two words"), ("x-trace", "third")]
        .map(|(name, value)| Header {
            name: name.into(),
            value: value.into(),
        })
        .to_vec();
    let adapter = Adapter::new(config).unwrap();
    let session = block_on(adapter.open(OpenRequest::default())).unwrap();
    block_on(session.close()).unwrap();
    assert!(directory.path().join("eof").is_file());
    println!("PASS Rust provider launch: route, ordered headers, initialize, and EOF");
}

fn text_submit(text: &str) -> SubmitRequest {
    SubmitRequest {
        request: MessageSubmitRequest {
            session_id: "session".into(),
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text(text),
                ..Default::default()
            }],
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn writes_one_native_turn_without_admitting_on_write() {
    verify_submit("submit-text", text_submit("hello"), false);
    let mut request = text_submit("");
    request.request.delivery = RequestedDeliveryMode::AUTO;
    request.request.messages[0].content = MessageContent::from_parts(&[
        ContentPart {
            part_type: ContentPartType::TEXT,
            text: "你好 <&>".into(),
            ..Default::default()
        },
        ContentPart {
            part_type: ContentPartType::TEXT,
            text: "second line".into(),
            ..Default::default()
        },
    ]);
    verify_submit("submit-parts", request, true);
    println!("2/2 Claude submit peer cases passed");
}

fn verify_submit(mode: &str, request: SubmitRequest, expand_prompts: bool) {
    let (mut config, directory, _) = fixture_config(mode);
    config.expand_prompts = expand_prompts;
    let adapter = Adapter::new(config).unwrap();
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();

    check_invalid_submits(session.as_ref());
    let mut submission = session.submit(request);
    let mut context = Context::from_waker(futures::task::noop_waker_ref());
    match submission.as_mut().poll(&mut context) {
        Poll::Pending => {}
        Poll::Ready(Err(error)) => panic!("native submit refused: {error}"),
        Poll::Ready(Ok(_)) => panic!("write alone must not admit a run"),
    }
    wait_for_turn(directory.path());
    assert!(matches!(
        block_on(session.submit(text_submit("again"))),
        Err(Error::RunActive)
    ));
    assert!(matches!(block_on(session.close()), Err(Error::RunActive)));
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.status.as_str(), "idle");
    assert!(state.active_run_id.is_none());
    assert!(state.active_runs.is_empty());
    fs::write(directory.path().join("release-turn"), []).unwrap();
    assert!(matches!(block_on(submission), Err(Error::SessionClosed)));
    assert!(matches!(
        block_on(session.submit(text_submit("after EOF"))),
        Err(Error::SessionClosed)
    ));
    block_on(session.close()).unwrap();
    assert!(directory.path().join("no-extra-turn").is_file());
    println!("PASS {mode}: one native turn, invalid and overlapping submits refused, no premature admission");
}

#[test]
fn claude_admission_waits_for_corroboration() {
    for mode in ["admission-single", "admission-list", "admission-compacting"] {
        let (adapter, directory, frames) = fixture(mode);
        let session = block_on(adapter.open(OpenRequest {
            session_id: "session".into(),
            ..Default::default()
        }))
        .unwrap();
        let mut submission = session.submit(text_submit("hello"));
        let mut context = Context::from_waker(futures::task::noop_waker_ref());
        assert!(submission.as_mut().poll(&mut context).is_pending());
        wait_for_turn(directory.path());
        let idle = block_on(session.state()).unwrap();
        assert_eq!(idle.status.as_str(), "idle");
        assert!(idle.active_run_id.is_none());
        assert!(submission.as_mut().poll(&mut context).is_pending());

        fs::write(directory.path().join("release-turn"), []).unwrap();
        let (admission, mut stream) = block_on(submission).expect(mode);
        assert_eq!(idle.current_model_id, "claude-test");
        let start = stream
            .next()
            .now_or_never()
            .expect("run.started is ready")
            .unwrap()
            .unwrap();
        let mut payload = serde_json::to_value(&start).unwrap()["payload"].clone();
        let expected: Vec<Value> = serde_json::from_str(
            &fs::read_to_string(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../..")
                    .join(&pin().corpus)
                    .join("admission-corroboration/expected-oxap.json"),
            )
            .unwrap(),
        )
        .unwrap();
        let run_id = admission.run_id.as_ref().unwrap();
        assert_eq!(start.envelope_type.as_str(), expected[0]["type"]);
        assert_eq!(start.sequence, Some(1));
        assert_eq!(start.run_id.as_ref(), Some(run_id));
        assert!(payload["started_at_ms"].as_i64().unwrap() > 0);
        payload["started_at_ms"] = expected[0]["payload"]["started_at_ms"].clone();
        payload["run_id"] = expected[0]["payload"]["run_id"].clone();
        assert_eq!(payload, expected[0]["payload"].clone());
        assert!(admission.accepted);
        assert_eq!(admission.model_id, payload["model_id"]);
        assert_eq!(admission.admission.as_str(), "started");
        assert_eq!(admission.effective_delivery.as_str(), "start");
        assert_eq!(admission.status.as_str(), "running");
        let running = block_on(session.state()).unwrap();
        assert_eq!(running.status.as_str(), "running");
        assert_eq!(running.active_run_id.as_ref(), Some(run_id));
        assert_eq!(running.current_model_id, frames[5]["raw"]["model"]);
        if mode == "admission-compacting" {
            let started = stream.next().now_or_never().unwrap().unwrap().unwrap();
            assert_eq!(started.envelope_type.as_str(), "run.compaction.started");
            assert_eq!(started.sequence, Some(2));
        }
        assert!(stream.next().poll_unpin(&mut context).is_pending());
        assert!(matches!(
            block_on(session.submit(text_submit("again"))),
            Err(Error::RunActive)
        ));
        println!("PASS {mode}: only corroborated turn admitted, run.started first, buffered metadata replayed");
    }
    println!("3/3 Claude admission peer cases passed");
}

#[test]
fn claude_admission_refuses_a_closed_session_after_corroboration() {
    let (adapter, directory, _) = fixture("admission-disconnect");
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    let mut submission = session.submit(text_submit("hello"));
    let mut context = Context::from_waker(futures::task::noop_waker_ref());
    assert!(submission.as_mut().poll(&mut context).is_pending());
    wait_for_turn(directory.path());
    fs::write(directory.path().join("release-turn"), []).unwrap();

    wait_until_closed(session.as_ref());
    assert!(directory.path().join("echo-drained").is_file());
    assert!(
        matches!(block_on(submission), Err(Error::SessionClosed)),
        "a closed session must not admit a run"
    );
    block_on(session.close()).unwrap();
    println!("PASS admission-disconnect: the reader drained the echo, then EOF refused the pending submit");
}

#[test]
fn claude_control_routing_preserves_native_order_across_admission() {
    let (adapter, directory, _) = fixture("admission-control-routing");
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    let mut submit = session.submit(text_submit("hello"));
    let mut context = Context::from_waker(futures::task::noop_waker_ref());
    assert!(submit.as_mut().poll(&mut context).is_pending());
    wait_for_peer(directory.path(), "before-echo-replied");
    let idle = block_on(session.state()).unwrap();
    assert!(idle.active_run_id.is_none());
    wait_for_peer(directory.path(), "controls-buffered");
    let (admission, stream) = block_on(submit).unwrap();
    let events = block_on(stream.collect::<Vec<_>>())
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        events
            .iter()
            .map(|event| event.envelope_type.as_str())
            .collect::<Vec<_>>(),
        [
            "run.started",
            "user.input.requested",
            "run.status.updated",
            "user.input.resolved",
            "run.completed"
        ]
    );
    assert!(events.iter().all(|event| event.run_id == admission.run_id));
    assert_eq!(
        events
            .iter()
            .map(|event| event.sequence)
            .collect::<Vec<_>>(),
        [Some(1), Some(2), Some(3), Some(4), Some(5)]
    );
    let resolved = serde_json::to_value(&events[3]).unwrap();
    assert_eq!(resolved["payload"]["status"], "cancelled");
    assert_eq!(events[3].in_reply_to.as_ref(), Some(&events[1].id));
    block_on(session.close()).unwrap();
    assert!(
        directory.path().join("eof").is_file(),
        "peer did not observe the expected replies"
    );
    println!(
        "PASS reverse controls: hook before admission, permissions ordered around the terminal"
    );
}

#[test]
fn claude_terminal_cleanup_preserves_event_order() {
    let (adapter, directory, _) = fixture("admission-terminal-cleanup");
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    let (admission, stream) = block_on(session.submit(text_submit("hello"))).unwrap();
    let events = block_on(stream.collect::<Vec<_>>())
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        events
            .iter()
            .map(|event| event.envelope_type.as_str())
            .collect::<Vec<_>>(),
        [
            "run.started",
            "action.call.requested",
            "action.call.started",
            "user.input.requested",
            "run.status.updated",
            "run.compaction.started",
            "action.call.cancelled",
            "user.input.resolved",
            "run.compaction.ended",
            "run.completed",
        ]
    );
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event.run_id, admission.run_id);
        assert_eq!(event.sequence, Some(index as u64 + 1));
    }
    assert_eq!(events[6].in_reply_to.as_ref(), Some(&events[2].id));
    assert_eq!(events[7].in_reply_to.as_ref(), Some(&events[3].id));
    let events = serde_json::to_value(events).unwrap();
    assert_eq!(events[7]["payload"]["status"], "cancelled");
    assert_eq!(events[8]["payload"]["outcome"], "failed");
    assert_eq!(
        events[8]["payload"]["compaction_id"],
        events[5]["payload"]["compaction_id"]
    );
    assert_eq!(
        events[8]["payload"]["error"]["code"],
        "claude_compaction_unreported"
    );
    assert!(block_on(session.state()).unwrap().active_run_id.is_none());
    block_on(session.close()).unwrap();
    wait_for_peer(directory.path(), "eof");
}

#[test]
fn claude_run_replays_streaming_and_settlement() {
    for (mode, case) in [
        ("run-streaming", "streaming-provenance"),
        ("run-buffered", "streaming-provenance"),
        ("run-settlement", "settlement-statuses"),
        ("run-hygiene", "hygiene-recovery"),
    ] {
        replay_run_events(mode, case);
    }
}

#[test]
fn claude_tools_replay_corpus() {
    replay_run_events("run-tools", "tool-lifecycle");
}

#[test]
fn claude_compaction_replays_the_pinned_corpus() {
    check_compaction("run-compaction");
    check_compaction("run-compaction-edges");
}

fn check_compaction(mode: &str) {
    let (adapter, directory, frames) = fixture(mode);
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    assert_eq!(block_on(session.state()).unwrap().status.as_str(), "idle");
    let updater = session.settings_updater().expect("live settings updater");
    let update = SessionSettingsUpdateRequest {
        session_id: "session".into(),
        reasoning_level: ReasoningLevel::HIGH,
        ..Default::default()
    };
    let mut expected = expected_run_events("compaction");
    if mode == "run-compaction-edges" {
        expected[7]["payload"]["error"] = json!({
            "code": "claude_compaction_unreported",
            "message": "the run ended before the CLI reported how its compaction ended"
        });
    }
    let turns = expected.split_inclusive(|event| {
        matches!(event["type"].as_str(), Some("run.completed" | "run.failed"))
    });
    let submits = frames.iter().filter(|frame| frame["action"] == "submit");
    assert_eq!(turns.clone().count(), submits.clone().count());
    for (index, (expected, frame)) in turns.zip(submits).enumerate() {
        let mut submit = text_submit(frame["raw"]["message"]["content"].as_str().unwrap());
        submit.request.delivery = RequestedDeliveryMode::AUTO;
        let (admission, mut stream) = block_on(session.submit(submit.clone())).unwrap();
        let mut events = Vec::new();
        events.push(block_on(stream.next()).unwrap().unwrap());
        let start = block_on(stream.next()).expect("stream stays open").unwrap();
        assert_eq!(start.envelope_type.as_str(), "run.compaction.started");
        events.push(start);
        assert!(matches!(
            block_on(updater.update_settings(update.clone())),
            Err(Error::RunActive)
        ));
        fs::write(directory.path().join(format!("continue-{index}")), []).unwrap();
        events.extend(
            block_on(stream.collect::<Vec<_>>())
                .into_iter()
                .map(Result::unwrap),
        );
        assert_run_events(&admission, &events, expected, mode);
        let mut trace = RunTrace::new(admission, adapter.describe(), events);
        trace.submitted = Some(submit.request);
        trace.assert_valid();
        assert_eq!(block_on(session.state()).unwrap().status.as_str(), "idle");
    }
    block_on(session.close()).unwrap();
    assert!(directory.path().join("eof").is_file());
    println!("PASS {mode}: {} envelopes over two runs", expected.len());
}

#[test]
fn claude_compaction_idle_settings_commit_only_after_acceptance() {
    let (adapter, directory, _) = fixture("live-settings");
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    let updater = session.settings_updater().expect("live settings updater");
    let tokens = CompactionPolicy {
        kind: CompactionKind::TOKENS,
        tokens: 120_000,
        ..Default::default()
    };
    let request = SessionSettingsUpdateRequest {
        session_id: "session".into(),
        reasoning_level: ReasoningLevel::HIGH,
        compaction_policy: Some(tokens.clone()),
        ..Default::default()
    };
    assert!(matches!(
        block_on(updater.update_settings(SessionSettingsUpdateRequest {
            session_id: "foreign".into(),
            ..request.clone()
        })),
        Err(Error::RunNotFound)
    ));
    assert!(matches!(
        block_on(updater.update_settings(SessionSettingsUpdateRequest {
            compaction_policy: Some(CompactionPolicy {
                kind: CompactionKind::SHARE,
                share_percent: 50,
                ..Default::default()
            }),
            ..request.clone()
        })),
        Err(Error::UnsupportedControl(_))
    ));
    let (applied, state) = block_on(updater.update_settings(request)).unwrap();
    assert_eq!(applied.reasoning_level, ReasoningLevel::HIGH);
    assert_eq!(state.reasoning_level, ReasoningLevel::HIGH);
    assert_eq!(applied.compaction_policy.as_ref(), Some(&tokens));
    assert_eq!(state.compaction_policy.as_ref(), Some(&tokens));
    let auto = CompactionPolicy {
        kind: CompactionKind::AUTO,
        ..Default::default()
    };
    let reset = SessionSettingsUpdateRequest {
        session_id: "session".into(),
        compaction_policy: Some(auto.clone()),
        ..Default::default()
    };
    let refused = block_on(updater.update_settings(reset.clone())).unwrap_err();
    assert!(refused.to_string().contains("fixture refusal"), "{refused}");
    assert_eq!(
        serde_json::to_value(block_on(session.state()).unwrap()).unwrap(),
        serde_json::to_value(&state).unwrap()
    );
    let (cleared, state) = block_on(updater.update_settings(reset)).unwrap();
    assert_eq!(cleared.previous_compaction_policy, Some(tokens));
    assert_eq!(cleared.compaction_policy.as_ref(), Some(&auto));
    assert_eq!(state.compaction_policy, Some(auto));
    assert_eq!(state.reasoning_level, ReasoningLevel::HIGH);
    block_on(session.close()).unwrap();
    assert!(directory.path().join("eof").is_file());
    assert!(matches!(
        block_on(updater.update_settings(SessionSettingsUpdateRequest {
            session_id: "session".into(),
            reasoning_level: ReasoningLevel::HIGH,
            ..Default::default()
        })),
        Err(Error::SessionClosed)
    ));
    println!("PASS live settings: accepted, refused, and retried native exchanges");
}

#[test]
fn claude_child_settlement_replays_deferred_runs() {
    for (mode, case) in [
        ("run-children", "background-children"),
        ("run-children-mixed", "background-children"),
        ("run-queued-continuation", "queued-continuation"),
    ] {
        let (adapter, directory, frames) = fixture(mode);
        let session = block_on(adapter.open(OpenRequest {
            session_id: "session".into(),
            ..Default::default()
        }))
        .unwrap();
        let expected = expected_run_events(case);
        let turns: Vec<_> = expected
            .split_inclusive(|event| event["type"] == "run.completed")
            .collect();
        let submits = frames.iter().filter(|frame| frame["action"] == "submit");
        assert_eq!(turns.len(), submits.clone().count());
        for (index, (expected, frame)) in turns.into_iter().zip(submits).enumerate() {
            let text = frame["raw"]["message"]["content"].as_str().unwrap();
            let mut submit = text_submit(text);
            submit.request.delivery = RequestedDeliveryMode::AUTO;
            let (admission, mut stream) = block_on(session.submit(submit.clone())).unwrap();
            wait_for_peer(directory.path(), &format!("deferred-{index}"));
            let state = block_on(session.state()).unwrap();
            assert_eq!(state.status.as_str(), "running", "{mode} turn {index}");
            assert_eq!(state.active_run_id, admission.run_id);
            assert!(matches!(
                block_on(session.submit(text_submit("overlap"))),
                Err(Error::RunActive)
            ));
            let prefix = expected.len() - 1;
            let mut events = block_on(stream.by_ref().take(prefix).collect::<Vec<_>>())
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert!(stream.next().now_or_never().is_none());
            fs::write(directory.path().join(format!("continue-{index}")), []).unwrap();
            events.extend(
                block_on(stream.collect::<Vec<_>>())
                    .into_iter()
                    .map(Result::unwrap),
            );
            assert_run_events(&admission, &events, expected, mode);
            assert_eq!(block_on(session.state()).unwrap().status.as_str(), "idle");
            let mut trace = RunTrace::new(admission, adapter.describe(), events);
            trace.submitted = Some(submit.request);
            trace.assert_valid();
        }
        block_on(session.close()).unwrap();
        assert!(directory.path().join("eof").is_file());
        println!(
            "PASS {mode}: {} corpus envelopes and exclusive ownership through settlement",
            expected.len()
        );
    }
}

#[test]
fn claude_child_settlement_requires_final_evidence_at_disconnect() {
    for mode in [
        "run-children-live-eof",
        "run-children-pending-eof",
        "run-children-settled-eof",
    ] {
        let (adapter, directory, frames) = fixture(mode);
        let session = block_on(adapter.open(OpenRequest {
            session_id: "session".into(),
            ..Default::default()
        }))
        .unwrap();
        let text = frames[2]["raw"]["message"]["content"].as_str().unwrap();
        let mut submit = session.submit(text_submit(text));
        if mode == "run-children-live-eof" {
            let (_, stream) = block_on(submit).unwrap();
            wait_for_peer(directory.path(), "deferred-0");
            fs::write(directory.path().join("continue-0"), []).unwrap();
            let events = block_on(stream.collect::<Vec<_>>())
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(events.len(), 2);
            assert_eq!(events[1].envelope_type.as_str(), "run.failed");
            let payload = serde_json::to_value(&events[1]).unwrap();
            assert_eq!(payload["payload"]["error"]["code"], "claude_process_exit");
            assert_eq!(payload["payload"]["settled_by"], "inferred");
        } else {
            let mut context = Context::from_waker(futures::task::noop_waker_ref());
            assert!(submit.as_mut().poll(&mut context).is_pending());
            wait_until_closed(session.as_ref());
            if mode == "run-children-pending-eof" {
                assert!(matches!(block_on(submit), Err(Error::SessionClosed)));
            } else {
                let (admission, stream) = block_on(submit).unwrap();
                let events = block_on(stream.collect::<Vec<_>>())
                    .into_iter()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                assert_run_events(
                    &admission,
                    &events,
                    &expected_run_events("background-children")[..2],
                    mode,
                );
            }
        }
        block_on(session.close()).unwrap();
        println!("PASS {mode}: the drain settled from available child evidence");
    }
}

#[test]
fn claude_tool_selection_replays_policy_denials() {
    for mode in ["run-selection-hook", "run-selection-gate"] {
        let (adapter, directory, frames) = fixture(mode);
        let session = block_on(adapter.open(OpenRequest {
            session_id: "session".into(),
            ..Default::default()
        }))
        .unwrap();
        let mut runs = 0;
        for (turn, frame) in frames
            .iter()
            .filter(|frame| frame["action"] == "submit")
            .enumerate()
        {
            let text = frame["raw"]["message"]["content"].as_str().unwrap();
            let mut submit = text_submit(text);
            submit.request.delivery = RequestedDeliveryMode::AUTO;
            if turn == 0 {
                let policy = if mode == "run-selection-hook" {
                    json!({"disallowed": ["Bash"]})
                } else {
                    json!({"allowed": ["Read"]})
                };
                submit.request.tool_choice =
                    Some(serde_json::value::to_raw_value(&policy).unwrap());
            }
            let (admission, stream) = block_on(session.submit(submit.clone())).expect(mode);
            fs::write(directory.path().join(format!("continue-{turn}")), []).unwrap();
            let events = block_on(stream.collect::<Vec<_>>())
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(
                events
                    .iter()
                    .map(|event| event.envelope_type.as_str())
                    .collect::<Vec<_>>(),
                [
                    "run.started",
                    "action.call.requested",
                    "action.call.started",
                    "action.call.failed",
                    "run.completed"
                ]
            );
            let failure = serde_json::to_value(&events[3]).unwrap();
            let code = if turn == 0 {
                "refused_by_policy"
            } else {
                "claude_tool_error"
            };
            assert_eq!(failure["payload"]["error"]["code"], code, "{mode}");
            if turn == 0 {
                let message = if mode == "run-selection-hook" {
                    "Bash is excluded by this run's tool_choice"
                } else {
                    "refused by the run's tool_choice"
                };
                assert_eq!(failure["payload"]["error"]["message"], message);
            }
            assert_eq!(events[3].in_reply_to.as_ref(), Some(&events[2].id));
            let mut trace = RunTrace::new(admission, adapter.describe(), events);
            trace.submitted = Some(submit.request);
            trace.assert_valid();
            runs += 1;
        }
        block_on(session.close()).unwrap();
        assert!(directory.path().join("eof").is_file());
        assert_eq!(runs, 2);
        println!("PASS {mode}: native refusal, linked tool failure, no permission ask, and no policy on the next run");
    }
}

#[test]
fn claude_permission_gates_retire_native_withdrawals() {
    let (adapter, directory, frames) = fixture("run-permission-withdrawal");
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    for (index, frame) in frames
        .iter()
        .filter(|frame| frame["action"] == "submit")
        .enumerate()
    {
        let text = frame["raw"]["message"]["content"].as_str().unwrap();
        let (admission, mut stream) = block_on(session.submit(text_submit(text))).unwrap();
        fs::write(directory.path().join(format!("continue-{index}")), []).unwrap();
        let prefix = block_on(stream.by_ref().take(4).collect::<Vec<_>>());
        let requested = prefix.last().unwrap().as_ref().unwrap();
        assert_eq!(requested.envelope_type.as_str(), "user.input.requested");
        let waiting = block_on(stream.next()).unwrap().unwrap();
        assert_eq!(waiting.envelope_type.as_str(), "run.status.updated");
        let overlapping = if index == 1 {
            let gate = block_on(stream.next()).unwrap().unwrap();
            assert_eq!(gate.envelope_type.as_str(), "user.input.requested");
            let waiting = block_on(stream.next()).unwrap().unwrap();
            assert_eq!(waiting.envelope_type.as_str(), "run.status.updated");
            Some(gate)
        } else {
            None
        };
        fs::write(
            directory.path().join(format!("continue-withdraw-{index}")),
            [],
        )
        .unwrap();
        let resolved = block_on(stream.next())
            .expect("native withdrawal must settle the gate")
            .unwrap();
        assert_eq!(resolved.envelope_type.as_str(), "user.input.resolved");
        assert_eq!(resolved.in_reply_to.as_ref(), Some(&requested.id));
        let payload = serde_json::to_value(&resolved).unwrap();
        assert_eq!(payload["payload"]["status"], "cancelled");
        let status = block_on(stream.next()).unwrap().unwrap();
        assert_eq!(status.envelope_type.as_str(), "run.status.updated");
        if let Some(gate) = overlapping {
            let payload = serde_json::to_value(&status).unwrap();
            assert_eq!(payload["payload"]["status"], "waiting_for_input");
            assert_eq!(
                payload["payload"]["pending_user_input_id"],
                gate.turn_id.unwrap().as_str()
            );
            assert_eq!(
                block_on(session.state()).unwrap().status.as_str(),
                "waiting_for_input"
            );
            fs::write(directory.path().join("continue-withdraw-overlapping"), []).unwrap();
            let cancelled = block_on(stream.next()).unwrap().unwrap();
            assert_eq!(cancelled.envelope_type.as_str(), "user.input.resolved");
            assert_eq!(cancelled.in_reply_to.as_ref(), Some(&gate.id));
            let running = block_on(stream.next()).unwrap().unwrap();
            assert_eq!(running.envelope_type.as_str(), "run.status.updated");
            let payload = serde_json::to_value(&running).unwrap();
            assert_eq!(payload["payload"]["status"], "running");
        }
        assert_eq!(
            block_on(session.state()).unwrap().status.as_str(),
            "running"
        );
        let answer = InteractionResolution {
            run_id: admission.run_id.unwrap(),
            responded_by: "user".into(),
            input: Some(UserInputResolveRequest {
                interaction_id: requested.turn_id.clone().unwrap(),
                answers: vec![InputAnswer {
                    question_id: "decision".into(),
                    selected_option_ids: vec!["allow".into()],
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            block_on(session.resolve(answer)),
            Err(Error::InteractionNotFound)
        );
        fs::write(
            directory.path().join(format!("continue-withdrawn-{index}")),
            [],
        )
        .unwrap();
        let tail = block_on(stream.collect::<Vec<_>>());
        assert_eq!(
            tail.last()
                .unwrap()
                .as_ref()
                .unwrap()
                .envelope_type
                .as_str(),
            "run.completed"
        );
    }
    block_on(session.close()).unwrap();
    assert!(directory.path().join("eof").is_file());
    println!("PASS native withdrawals: three gates retired, an overlapping gate kept the run waiting, no native replies");
}

#[test]
fn claude_permission_gates_replay_corpus() {
    let (adapter, directory, frames) = fixture("run-permissions");
    let mut open = OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    };
    open.participant.id = "operator".into();
    let session = block_on(adapter.open(open.clone())).unwrap();
    let expected = expected_run_events("permission-gates");
    assert_eq!(expected.len(), 18);
    for ((index, expected), frame) in expected
        .chunks(9)
        .enumerate()
        .zip(frames.iter().filter(|frame| frame["action"] == "submit"))
    {
        let mut submit = text_submit(frame["raw"]["message"]["content"].as_str().unwrap());
        submit.request.delivery = RequestedDeliveryMode::AUTO;
        let (admission, mut stream) = block_on(session.submit(submit.clone())).unwrap();
        fs::write(directory.path().join(format!("continue-{index}")), []).unwrap();
        let mut events = Vec::new();
        let gate = loop {
            let event = block_on(stream.next())
                .expect("permission was not published")
                .unwrap();
            let gate = (event.envelope_type.as_str() == "user.input.requested").then(|| {
                serde_json::from_value::<UserInputRequestedPayload>(
                    serde_json::to_value(&event).unwrap()["payload"].clone(),
                )
                .unwrap()
            });
            events.push(event);
            if let Some(gate) = gate {
                break gate;
            }
        };
        assert_eq!(gate.responded_by.as_str(), "operator");
        let waiting = block_on(stream.next()).unwrap().unwrap();
        assert_eq!(waiting.envelope_type.as_str(), "run.status.updated");
        events.push(waiting);
        let state = block_on(session.state()).unwrap();
        assert_eq!(state.status.as_str(), "waiting_for_input");
        assert!(state.active_runs.is_empty());
        let mut answer = InteractionResolution {
            run_id: gate.run_id.clone(),
            responded_by: "bystander".into(),
            input: Some(UserInputResolveRequest {
                interaction_id: gate.interaction_id,
                run_id: gate.run_id,
                session_id: gate.session_id,
                requested_by: gate.requested_by,
                responded_by: gate.responded_by,
                answers: vec![InputAnswer {
                    question_id: "decision".into(),
                    selected_option_ids: vec!["retry".into()],
                    ..Default::default()
                }],
            }),
            ..Default::default()
        };
        assert_eq!(
            block_on(session.resolve(answer.clone())),
            Err(Error::WrongResponder)
        );
        answer.responded_by = "operator".into();
        assert_eq!(
            block_on(session.resolve(answer.clone())),
            Err(Error::InvalidResolution)
        );
        answer.input.as_mut().unwrap().answers[0].selected_option_ids =
            vec![if index == 0 { "allow" } else { "deny" }.into()];
        let mut unnamed = answer.clone();
        unnamed.responded_by = Default::default();
        unnamed.input.as_mut().unwrap().responded_by = Default::default();
        assert_eq!(
            block_on(session.resolve(unnamed)),
            Err(Error::WrongResponder)
        );
        let mut foreign = answer.clone();
        foreign.input.as_mut().unwrap().run_id = "another-run".into();
        assert_eq!(
            block_on(session.resolve(foreign)),
            Err(Error::InvalidResolution)
        );
        block_on(session.resolve(answer.clone())).unwrap();
        assert_eq!(
            block_on(session.resolve(answer)),
            Err(Error::InteractionNotFound)
        );
        events.extend(
            block_on(stream.collect::<Vec<_>>())
                .into_iter()
                .map(Result::unwrap),
        );
        let mut expected = expected.to_vec();
        for event in &mut expected {
            if event["payload"]["responded_by"] == "user" {
                event["payload"]["responded_by"] = json!("operator");
            }
        }
        assert_run_events(&admission, &events, &expected, "permission-gates");
        let mut trace = RunTrace::new(admission, adapter.describe(), events);
        trace.opened = Some(open.clone());
        trace.submitted = Some(submit.request);
        trace.assert_valid();
    }
    block_on(session.close()).unwrap();
    assert!(directory.path().join("eof").is_file());
    println!("PASS permission gates: 2 runs and 18 corpus envelopes, exact native decisions");
}

#[test]
fn claude_tools_settle_open_calls_and_ignore_foreign_results() {
    let (adapter, directory, frames) = fixture("run-tools-edges");
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    for (index, frame) in frames
        .iter()
        .filter(|frame| frame["action"] == "submit")
        .enumerate()
    {
        let mut submit = text_submit(frame["raw"]["message"]["content"].as_str().unwrap());
        submit.request.delivery = RequestedDeliveryMode::AUTO;
        let (admission, stream) = block_on(session.submit(submit.clone())).unwrap();
        fs::write(directory.path().join(format!("continue-{index}")), []).unwrap();
        let events = block_on(stream.collect::<Vec<_>>())
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let actions: Vec<_> = events
            .iter()
            .filter(|event| event.tool_call_id.is_some())
            .collect();
        let terminal = events.last().unwrap();
        match index {
            0 => {
                assert_eq!(
                    actions
                        .iter()
                        .map(|event| event.envelope_type.as_str())
                        .collect::<Vec<_>>(),
                    [
                        "action.call.requested",
                        "action.call.started",
                        "action.call.requested",
                        "action.call.started",
                        "action.call.cancelled",
                        "action.call.cancelled"
                    ]
                );
                assert_eq!(actions[4].in_reply_to.as_ref(), Some(&actions[1].id));
                assert_eq!(actions[5].in_reply_to.as_ref(), Some(&actions[3].id));
                let request = serde_json::to_value(actions[2]).unwrap();
                assert_eq!(request["payload"]["name"], "Task");
                assert_eq!(request["payload"].get("arguments_json"), Some(&Value::Null));
                assert_eq!(terminal.envelope_type.as_str(), "run.completed");
            }
            1 => {
                assert_eq!(actions.len(), 3);
                assert_eq!(actions[2].envelope_type.as_str(), "action.call.completed");
                assert_eq!(
                    serde_json::to_value(actions[2]).unwrap()["payload"]["result"],
                    json!([{"type": "text", "text": "data"}])
                );
                assert_eq!(terminal.envelope_type.as_str(), "run.completed");
            }
            2 => {
                assert_eq!(actions.len(), 3);
                assert_eq!(actions[2].envelope_type.as_str(), "action.call.cancelled");
                assert_eq!(terminal.envelope_type.as_str(), "run.failed");
                assert_eq!(
                    serde_json::to_value(terminal).unwrap()["payload"]["error"],
                    json!({"code":"claude_tool_lifecycle","message":"duplicate tool call"})
                );
            }
            _ => unreachable!(),
        }
        let mut trace = RunTrace::new(admission, adapter.describe(), events);
        trace.submitted = Some(submit.request);
        trace.assert_valid();
    }
    block_on(session.close()).unwrap();
    assert!(directory.path().join("eof").is_file());
    println!("PASS tool edges: ordered cleanup, foreign and late results, structured result, duplicate call");
}

fn replay_run_events(mode: &str, case: &str) {
    let (adapter, directory, frames) = fixture(mode);
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    let expected = expected_run_events(case);
    let runs: Vec<_> = expected
        .split_inclusive(|event| {
            matches!(event["type"].as_str(), Some("run.completed" | "run.failed"))
        })
        .collect();
    assert_eq!(
        frames
            .iter()
            .filter(|frame| frame["action"] == "submit")
            .count(),
        runs.len()
    );
    for (index, (expected, frame)) in runs
        .iter()
        .zip(frames.iter().filter(|frame| frame["action"] == "submit"))
        .enumerate()
    {
        let text = frame["raw"]["message"]["content"].as_str().unwrap();
        let mut submit = text_submit(text);
        submit.request.delivery = RequestedDeliveryMode::AUTO;
        let (admission, stream) = block_on(session.submit(submit.clone())).unwrap();
        if mode == "run-streaming" {
            let running = block_on(session.state()).unwrap();
            assert_eq!(running.transcript_cursor, "1");
        }
        fs::write(directory.path().join(format!("continue-{index}")), []).unwrap();
        let actual: Vec<_> = block_on(stream.collect::<Vec<_>>())
            .into_iter()
            .collect::<Result<Vec<Envelope>, _>>()
            .unwrap();
        assert_run_events(
            &admission,
            &actual,
            expected,
            &format!("{mode} run {index}"),
        );
        let idle = block_on(session.state()).unwrap();
        assert_eq!(idle.status.as_str(), "idle");
        assert!(idle.active_run_id.is_none());
        assert!(idle.active_runs.is_empty());
        assert_eq!(idle.transcript_cursor, expected.len().to_string());
        if case == "tool-lifecycle" {
            let mut trace = RunTrace::new(admission, adapter.describe(), actual);
            trace.submitted = Some(submit.request);
            trace.assert_valid();
        }
    }
    block_on(session.close()).unwrap();
    assert!(directory.path().join("eof").is_file());
    println!(
        "PASS {mode}: {} runs and {} corpus envelopes",
        runs.len(),
        expected.len()
    );
}

#[test]
fn claude_journal_recovers_live_and_completed_runs() {
    let (config, directory, _) = fixture_config("run-streaming");
    let adapter = Adapter::new(Config {
        journal_capacity: 2,
        ..config
    })
    .unwrap();
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    let (admission, original) = block_on(session.submit(text_submit("hello"))).unwrap();
    let run_id = admission.run_id.unwrap();
    let resume = |after_sequence| {
        block_on(session.resume(ResumeRequest {
            run_id: run_id.clone(),
            after_sequence,
        }))
    };
    let (live, replay) = resume(0).expect("resume the live run from the beginning");
    assert_eq!((live.replayed_from, live.replayed_through), (1, 1));
    assert_eq!(live.state.active_run_id.as_ref(), Some(&run_id));
    let (head, mut follow) = resume(1).unwrap();
    assert_eq!((head.replayed_from, head.replayed_through), (1, 1));
    assert!(follow.next().now_or_never().is_none());
    assert!(matches!(resume(2), Err(Error::ReplayCursorFuture)));
    assert!(matches!(
        block_on(session.resume(ResumeRequest {
            run_id: session.native_session_id().unwrap().into(),
            after_sequence: 0,
        })),
        Err(Error::RunNotFound)
    ));

    fs::write(directory.path().join("continue-0"), []).unwrap();
    let original = stream_bytes(original);
    assert_eq!(original.len(), 5);
    assert_eq!(stream_bytes(replay), original);
    assert_eq!(stream_bytes(follow), original[1..]);
    println!(
        "PASS live recovery: {} original envelopes matched byte for byte",
        original.len()
    );

    assert!(matches!(
        resume(2),
        Err(Error::ReplayGap(ReplayGap {
            requested_after: 2,
            oldest_available: 4,
            latest_available: 5,
        }))
    ));
    let (done, suffix) = resume(3).unwrap();
    assert_eq!(done.state.status.as_str(), "idle");
    assert_eq!((done.replayed_from, done.replayed_through), (4, 5));
    assert_eq!(stream_bytes(suffix), original[3..]);
    let (done, eof) = resume(5).unwrap();
    assert_eq!((done.replayed_from, done.replayed_through), (5, 5));
    assert!(stream_bytes(eof).is_empty());
    block_on(session.close()).unwrap();
    assert!(directory.path().join("eof").is_file());
    assert!(matches!(resume(5), Err(Error::SessionClosed)));
    println!("PASS completed recovery: cursor gap 2/4/5, 2 retained envelopes, empty replay at end and explicit close");
}

#[test]
fn claude_journal_recovers_the_inferred_terminal_after_disconnect() {
    let (adapter, directory, _) = fixture("run-process-exit");
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    let (admission, original) = block_on(session.submit(text_submit("hello"))).unwrap();
    fs::write(directory.path().join("continue-0"), []).unwrap();
    let original = stream_bytes(original);
    wait_until_closed(session.as_ref());
    let (recovery, replay) = block_on(session.resume(ResumeRequest {
        run_id: admission.run_id.unwrap(),
        after_sequence: 1,
    }))
    .expect("resume the settled run after native EOF");
    assert_eq!((recovery.replayed_from, recovery.replayed_through), (2, 3));
    assert_eq!(recovery.state.status.as_str(), "idle");
    assert_eq!(original.len(), 3);
    assert_eq!(stream_bytes(replay), original[1..]);
    block_on(session.close()).unwrap();
    println!(
        "PASS disconnect recovery: {} retained envelopes including inferred failure",
        original.len() - 1
    );
}

fn stream_bytes(stream: oxap_adapter::EventStream) -> Vec<Vec<u8>> {
    block_on(
        stream
            .map(|event| serde_json::to_vec(&event.unwrap()).unwrap())
            .collect(),
    )
}

#[test]
fn claude_interrupt_replays_the_corpus_and_keeps_ownership() {
    check_interrupt("run-interrupt-held", "run.cancelled");
    check_interrupt("run-interrupt-immediate", "run.cancelled");
}

#[test]
fn claude_compaction_closes_as_cancelled_before_the_run_terminal() {
    check_interrupt("run-interrupt-compaction", "run.cancelled");
}

#[test]
fn claude_interrupt_arbitrates_terminal_and_receipt_order() {
    check_interrupt("run-interrupt-terminal-first", "run.cancelled");
    check_interrupt("run-interrupt-completion", "run.completed");
}

#[test]
fn claude_interrupt_requires_a_valid_receipt_for_cancellation() {
    check_interrupt("run-interrupt-refused", "run.failed");
    check_interrupt("run-interrupt-malformed", "run.failed");
    check_interrupt("run-interrupt-no-receipt", "run.failed");
}

fn check_interrupt(mode: &str, terminal: &str) {
    let (adapter, directory, _) = fixture(mode);
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    let mut submit = text_submit("hello");
    submit.request.delivery = RequestedDeliveryMode::AUTO;
    let (admission, mut stream) = block_on(session.submit(submit.clone())).unwrap();
    let run = admission.run_id.as_ref().unwrap();
    let mut events = vec![
        block_on(stream.next()).unwrap().unwrap(),
        block_on(stream.next()).unwrap().unwrap(),
    ];
    assert!(matches!(
        block_on(session.cancel("unknown".into())),
        Err(Error::RunNotFound)
    ));
    let mut cancel = session.cancel(run.clone());
    let mut context = Context::from_waker(futures::task::noop_waker_ref());
    assert!(
        cancel.as_mut().poll(&mut context).is_pending(),
        "{mode}: interrupt did not wait for receipt"
    );
    wait_for_peer(directory.path(), "interrupt-observed");
    let mut duplicate = session.cancel(run.clone());
    assert!(duplicate.as_mut().poll(&mut context).is_pending());
    fs::write(directory.path().join("continue-0"), []).unwrap();
    if mode == "run-interrupt-completion" {
        events.push(block_on(stream.next()).unwrap().unwrap());
        assert_eq!(events[2].envelope_type.as_str(), terminal);
        assert!(matches!(
            block_on(session.submit(text_submit("too early"))),
            Err(Error::RunActive)
        ));
        fs::write(directory.path().join("continue-1"), []).unwrap();
    }
    if mode == "run-interrupt-terminal-first" {
        wait_for_peer(directory.path(), "terminal-sent");
        fs::write(directory.path().join("continue-1"), []).unwrap();
    }
    let ack = block_on(cancel);
    assert_eq!(block_on(duplicate), ack);
    if mode == "run-interrupt-held" {
        assert_eq!(block_on(session.cancel(run.clone())), ack);
        assert!(matches!(
            block_on(session.submit(text_submit("too early"))),
            Err(Error::RunActive)
        ));
        assert!(matches!(block_on(session.close()), Err(Error::RunActive)));
        assert_eq!(
            block_on(session.state()).unwrap().active_run_id.as_ref(),
            Some(run)
        );
        assert!(stream.next().now_or_never().is_none());
        fs::write(directory.path().join("continue-1"), []).unwrap();
    }
    if terminal == "run.failed" {
        assert!(matches!(ack, Err(Error::Harness(_))), "{mode}: {ack:?}");
    } else {
        let ack = ack.unwrap();
        assert!(ack.accepted);
        assert_eq!(ack.status.as_str(), "cancelling");
        assert_eq!(&ack.run_id, run);
        assert_eq!(ack.session_id, admission.session_id);
    }
    events.extend(
        block_on(stream.collect::<Vec<_>>())
            .into_iter()
            .map(Result::unwrap),
    );
    let last = events.len() - 1;
    if mode == "run-interrupt-compaction" {
        assert_eq!(events.len(), 5);
        let start = serde_json::to_value(&events[2]).unwrap();
        let end = serde_json::to_value(&events[3]).unwrap();
        assert_eq!(start["type"], "run.compaction.started");
        assert_eq!(end["type"], "run.compaction.ended");
        assert_eq!(
            end["payload"]["compaction_id"],
            start["payload"]["compaction_id"]
        );
        assert_eq!(end["payload"]["outcome"], "cancelled");
        assert!(end["payload"]["error"].is_null());
        let mut trace = RunTrace::new(admission.clone(), adapter.describe(), events.clone());
        trace.submitted = Some(submit.request);
        trace.cancelled = true;
        trace.assert_valid();
    } else {
        assert_eq!(events.len(), 3);
    }
    assert_eq!(events[last].envelope_type.as_str(), terminal);
    assert_eq!(events[last].sequence, Some(events.len() as u64));
    if terminal == "run.cancelled" && mode != "run-interrupt-compaction" {
        assert_run_events(
            &admission,
            &events,
            &expected_run_events("interrupt-cancel"),
            mode,
        );
    }
    if terminal == "run.failed" {
        let event = serde_json::to_value(&events[2]).unwrap();
        assert_eq!(
            event["payload"]["error"]["code"],
            "claude_aborted_streaming"
        );
    }
    let retry = block_on(session.cancel(run.clone()));
    let status = terminal.strip_prefix("run.").unwrap();
    if status == "cancelled" {
        let retry = retry.unwrap();
        assert!(retry.accepted);
        assert_eq!(retry.status.as_str(), status);
        assert_eq!(&retry.run_id, run);
    } else {
        assert!(
            matches!(
                retry,
                Err(Error::RunAlreadyTerminal {
                    run_id: Some(ref id),
                    status: Some(ref actual),
                }) if id == run && actual.as_str() == status
            ),
            "{mode}: {retry:?}"
        );
    }
    let (recovery, replay) = block_on(session.resume(ResumeRequest {
        run_id: run.clone(),
        after_sequence: 2,
    }))
    .unwrap();
    assert!(recovery.state.active_run_id.is_none());
    assert_eq!(
        stream_bytes(replay),
        events[2..]
            .iter()
            .map(|event| serde_json::to_vec(event).unwrap())
            .collect::<Vec<_>>()
    );
    block_on(session.close()).unwrap();
    assert!(matches!(
        block_on(session.cancel(run.clone())),
        Err(Error::SessionClosed)
    ));
    if mode != "run-interrupt-no-receipt" {
        assert!(directory.path().join("eof").is_file());
    }
    println!(
        "PASS {mode}: {} envelopes, one {terminal}, one native interrupt",
        events.len()
    );
}

fn expected_run_events(case: &str) -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(&pin().corpus)
        .join(case)
        .join("expected-oxap.json");
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn assert_run_events(
    admission: &oxap_protocol::MessageSubmitResponse,
    actual: &[Envelope],
    expected: &[Value],
    label: &str,
) {
    assert_eq!(
        actual
            .iter()
            .map(|event| event.envelope_type.as_str())
            .collect::<Vec<_>>(),
        expected
            .iter()
            .map(|event| event["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        "{label}"
    );
    let mut event_ids = std::collections::HashMap::<String, Value>::new();
    let mut tool_ids = std::collections::HashMap::new();
    let mut interaction_ids = std::collections::HashMap::new();
    let mut compaction_ids = std::collections::HashMap::new();
    for (event, expected) in actual.iter().zip(expected) {
        let mut event = serde_json::to_value(event).unwrap();
        if !event["in_reply_to"].is_null() {
            event["in_reply_to"] = event_ids[event["in_reply_to"].as_str().unwrap()].clone();
        }
        assert!(event_ids
            .insert(
                event["id"].as_str().unwrap().to_owned(),
                expected["id"].clone()
            )
            .is_none());
        if let Some(id) = event["tool_call_id"].as_str() {
            assert_eq!(event["payload"]["tool_call_id"], id);
            if event["type"] == "action.call.requested" {
                assert!(tool_ids
                    .insert(id.to_owned(), expected["tool_call_id"].clone())
                    .is_none());
            }
            let normalized = tool_ids[id].clone();
            event["tool_call_id"] = normalized.clone();
            event["payload"]["tool_call_id"] = normalized;
        }
        if let Some(id) = event["turn_id"].as_str() {
            assert_eq!(event["payload"]["interaction_id"], id);
            if event["type"] == "user.input.requested" {
                assert!(interaction_ids
                    .insert(id.to_owned(), expected["turn_id"].clone())
                    .is_none());
            }
            let normalized = interaction_ids[id].clone();
            event["turn_id"] = normalized.clone();
            event["payload"]["interaction_id"] = normalized;
        }
        if let Some(id) = event["payload"]["compaction_id"].as_str() {
            if event["type"] == "run.compaction.started" {
                assert!(compaction_ids
                    .insert(id.to_owned(), expected["payload"]["compaction_id"].clone())
                    .is_none());
            }
            event["payload"]["compaction_id"] = compaction_ids[id].clone();
        }
        if let Some(id) = event["payload"]["pending_user_input_id"].as_str() {
            event["payload"]["pending_user_input_id"] = interaction_ids[id].clone();
        }
        if event["type"] == "run.status.updated" {
            assert!(event["payload"]["updated_at_ms"].as_i64().unwrap() > 0);
            event["payload"]["updated_at_ms"] = expected["payload"]["updated_at_ms"].clone();
        }
        assert_eq!(event["run_id"], admission.run_id.as_ref().unwrap().as_str());
        assert_eq!(event["payload"]["run_id"], event["run_id"]);
        let message = &event["payload"]["message_id"];
        if !message.is_null() {
            assert_eq!(message, admission.message_ids[0].as_str());
            event["payload"]["message_id"] = expected["payload"]["message_id"].clone();
        }
        let final_id = &event["payload"]["final_response"]["id"];
        if !final_id.is_null() {
            assert_eq!(final_id, admission.message_ids[0].as_str());
            event["payload"]["final_response"]["id"] =
                expected["payload"]["final_response"]["id"].clone();
        }
        assert!(event["timestamp_ms"].as_i64().unwrap() > 0);
        event["timestamp_ms"] = expected["timestamp_ms"].clone();
        event["id"] = expected["id"].clone();
        event["run_id"] = expected["run_id"].clone();
        event["payload"]["run_id"] = expected["payload"]["run_id"].clone();
        if event["type"] == "run.started" {
            assert!(event["payload"]["started_at_ms"].as_i64().unwrap() > 0);
            event["payload"]["started_at_ms"] = expected["payload"]["started_at_ms"].clone();
        }
        assert_eq!(&event, expected, "{label}");
    }
}

#[test]
fn claude_arbitration_drains_stdout_before_settling() {
    for (mode, case) in [
        ("run-process-exit", "process-exit"),
        ("run-malformed", "malformed-stdout"),
        ("run-native-wins", "hygiene-recovery"),
        ("run-native-buffered", "hygiene-recovery"),
        ("run-aborted", "hygiene-recovery"),
    ] {
        let (adapter, directory, _) = fixture(mode);
        let session = block_on(adapter.open(OpenRequest {
            session_id: "session".into(),
            ..Default::default()
        }))
        .unwrap();
        let mut submission = session.submit(text_submit("hello"));
        let mut context = Context::from_waker(futures::task::noop_waker_ref());
        assert!(submission.as_mut().poll(&mut context).is_pending());
        if mode == "run-native-buffered" {
            wait_until_closed(session.as_ref());
        }
        let (admission, stream) = block_on(submission).expect(mode);
        fs::write(directory.path().join("continue-0"), []).unwrap();
        let actual = block_on(stream.collect::<Vec<_>>())
            .into_iter()
            .collect::<Result<Vec<Envelope>, _>>()
            .unwrap();
        let mut expected = expected_run_events(case);
        if mode == "run-native-wins" {
            expected[2]["extensions"]["com.anthropic.claude-code.structured_output"] =
                json!({"findings": [{"line": 3}]});
        }
        if mode == "run-aborted" {
            let terminal = &mut expected[2];
            terminal["type"] = json!("run.failed");
            let payload = terminal["payload"].as_object_mut().unwrap();
            payload.remove("final_response");
            payload.remove("stop_reason");
            payload.insert(
                "error".into(),
                json!({
                    "code": "claude_aborted_tools", "message": "fixture abort"
                }),
            );
        }
        assert_run_events(&admission, &actual, &expected, mode);
        wait_until_closed(session.as_ref());
        assert!(matches!(
            block_on(session.submit(text_submit("retry"))),
            Err(Error::SessionClosed)
        ));
        block_on(session.close()).unwrap();
        println!("PASS {mode}: {} envelopes and one terminal", actual.len());
    }
}

fn wait_until_closed(session: &dyn oxap_adapter::Session) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !matches!(block_on(session.state()), Err(Error::SessionClosed)) {
        assert!(Instant::now() < deadline, "transport did not close");
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for_turn(directory: &Path) {
    wait_for_peer(directory, "turn-observed");
}

fn wait_for_peer(directory: &Path, marker: &str) {
    let observed = directory.join(marker);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !observed.is_file() {
        assert!(
            Instant::now() < deadline,
            "peer did not write {marker}. Last reverse control reply: {}",
            fs::read_to_string(directory.join("last-control-reply")).unwrap_or_default()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn dropping_an_uncorroborated_submit_allows_close() {
    let (adapter, directory, _) = fixture("submit-abandon");
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    let mut submission = session.submit(text_submit("hello"));
    let mut context = Context::from_waker(futures::task::noop_waker_ref());
    assert!(submission.as_mut().poll(&mut context).is_pending());
    wait_for_turn(directory.path());
    assert_eq!(block_on(session.close()), Err(Error::RunActive));
    drop(submission);

    block_on(session.close()).expect("dropping submit must release the session for close");
    assert!(directory.path().join("eof").is_file());
    assert!(matches!(
        block_on(session.state()),
        Err(Error::SessionClosed)
    ));
    assert!(matches!(
        block_on(session.submit(text_submit("retry"))),
        Err(Error::SessionClosed)
    ));
    println!("PASS submit-abandon: caller dropped submit after native write, then closed the session and the peer observed EOF");
}

fn check_invalid_submits(session: &dyn oxap_adapter::Session) {
    let original = serde_json::to_value(text_submit("invalid").request).unwrap();
    let submit_changed = |field: &str, value| {
        let mut wire = original.clone();
        wire[field] = value;
        block_on(session.submit(SubmitRequest {
            request: serde_json::from_value(wire).unwrap(),
            ..Default::default()
        }))
        .err()
        .expect("invalid request admitted")
    };
    let user_message = &original["messages"][0];
    for (field, invalid) in [
        ("session_id", json!("")),
        ("messages", json!([])),
        ("messages", json!([user_message, user_message])),
        (
            "messages",
            json!([{"role": "assistant", "content": "invalid"}]),
        ),
        (
            "messages",
            json!([{"role": "user", "content": [{"type": "image"}]}]),
        ),
        ("delivery", json!("start")),
    ] {
        assert_eq!(submit_changed(field, invalid), Error::InvalidSubmission);
    }
    assert_eq!(
        submit_changed("session_id", json!("other")),
        Error::RunNotFound
    );
    for (field, value, feature) in [
        ("delivery", json!("queue"), FEATURE_DELIVERY_QUEUE),
        ("delivery", json!("steer"), FEATURE_DELIVERY_STEER),
        ("delivery", json!("btw"), FEATURE_DELIVERY_BTW),
        ("instructions", json!("invalid"), FEATURE_INSTRUCTIONS),
        ("model_id", json!("other"), FEATURE_MODEL_SELECTION),
        ("output_schema", json!({}), FEATURE_STRUCTURED_OUTPUT),
    ] {
        assert!(
            matches!(submit_changed(field, value), Error::UnsupportedControl(control) if control.feature == feature && control.reason == "unadvertised")
        );
    }
    for invalid in [
        json!({}),
        json!({"allowed": [], "disallowed": []}),
        json!({"allowed": null}),
    ] {
        assert!(matches!(
            submit_changed("tool_choice", invalid),
            Error::UnsupportedControl(control)
                if control.feature == FEATURE_TOOL_SELECTION && control.reason == "unsatisfiable"
        ));
    }
}

#[test]
fn a_failed_native_write_retires_the_session() {
    let (adapter, directory, _) = fixture("submit-write-refused");
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    assert!(matches!(
        block_on(session.submit(text_submit("undeliverable"))),
        Err(Error::Harness(detail)) if detail.contains("Broken pipe")
    ));
    assert!(matches!(
        block_on(session.state()),
        Err(Error::SessionClosed)
    ));
    assert!(matches!(
        block_on(session.submit(text_submit("retry"))),
        Err(Error::SessionClosed)
    ));
    fs::write(directory.path().join("release-turn"), []).unwrap();
    block_on(session.close()).unwrap();
    println!("PASS submit-write-refused: broken native stdin returned a write error and closed the session");
}

#[test]
fn lists_the_idle_gateway_catalog_and_replaces_it_on_refresh() {
    let (adapter, directory, frames) = fixture("catalog");
    let session = block_on(adapter.open(OpenRequest {
        session_id: "session".into(),
        ..Default::default()
    }))
    .unwrap();
    let lister = session
        .tool_lister()
        .expect("Claude serves action.tools.list");
    assert!(matches!(
        block_on(lister.tools(ToolsListRequest {
            session_id: Some("session".into()),
            ..Default::default()
        })),
        Err(Error::DegradedControl(feature)) if feature == FEATURE_TOOLS_LIST
    ));
    let request = ToolsListRequest {
        session_id: Some("session".into()),
        allow_degraded_features: vec![FEATURE_TOOLS_LIST.into()],
    };
    assert!(matches!(
        block_on(lister.tools(ToolsListRequest {
            session_id: Some("other".into()),
            ..request.clone()
        })),
        Err(Error::RunNotFound)
    ));
    let mut expected = frames
        .iter()
        .map(|frame| &frame["raw"]["catalog"])
        .filter(|catalog| !catalog.is_null());
    let empty = expected.next().unwrap();
    let populated = expected.next().unwrap();
    let list = || {
        let reply = block_on(lister.tools(request.clone())).unwrap();
        assert_eq!(reply.revision, pin().capability_revision);
        serde_json::to_value(reply.tools).unwrap()
    };
    let publish = |step: &str| {
        fs::write(directory.path().join(step), []).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while block_on(session.state()).unwrap().current_model_id != step {
            assert!(Instant::now() < deadline, "idle init {step} did not arrive");
            thread::sleep(Duration::from_millis(10));
        }
    };
    assert_eq!(&list(), empty);
    publish("publish-initial");
    assert_eq!(&list(), populated);
    let mut unscoped = empty.clone();
    unscoped.as_object_mut().unwrap().remove("session_id");
    for session_id in [None, Some("".into())] {
        let reply = block_on(lister.tools(ToolsListRequest {
            session_id,
            ..request.clone()
        }))
        .unwrap();
        assert_eq!(serde_json::to_value(reply.tools).unwrap(), unscoped);
    }
    publish("publish-refresh");
    let mut refreshed = populated.clone();
    refreshed["sources"].as_array_mut().unwrap().truncate(2);
    let tool = &mut refreshed["tools"][3];
    tool["source"] = json!("mcp:files");
    refreshed["tools"] = json!([tool]);
    assert_eq!(list(), refreshed);
    block_on(session.close()).unwrap();
    assert!(matches!(
        block_on(lister.tools(request)),
        Err(Error::SessionClosed)
    ));
    assert!(directory.path().join("eof").is_file());
    println!("PASS catalog: two corpus catalogs, scoped refresh, refusals and gateway EOF");
}
