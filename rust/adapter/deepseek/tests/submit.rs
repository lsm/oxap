#![cfg(unix)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use oxap_adapter::{
    testkit, Error, EventStream, OpenRequest, ResumeRequest, Session as SessionContract,
    SubmitRequest,
};
use oxap_adapter_deepseek::adapter::{pin, Adapter, Config};
use oxap_adapter_deepseek::native::{SERVER_NAME, SERVER_VERSION};
use oxap_adapter_deepseek::process::ProcessConfig;
use oxap_adapter_deepseek::runtime::Runtime;
use oxap_adapter_deepseek::session::Session;
use oxap_protocol::{
    ActionCallPayload, Admission, CompactionKind, CompactionPolicy, ContentDeltaPayload,
    EffectiveDeliveryMode, EnvelopeType, Message, MessageContent, MessageRole,
    MessageSubmitRequest, MessageSubmitResponse, Participant, ReasoningLevel,
    RequestedDeliveryMode, RunCompletedPayload, RunFailedPayload, RunStartedPayload, RunStatus,
    SessionModelSwitchRequest, SessionStatus, SupportLevel, FEATURE_SESSION_MODEL_SWITCH,
    SETTLED_BY_INFERRED,
};
use serde_json::Value;

static SPAWNING: Mutex<()> = Mutex::new(());
static NEXT: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    _serial: MutexGuard<'static, ()>,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::write(self.dir.join("release"), "");
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn notify(method: &str, params: &str) -> String {
    format!(
        "printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"method\":\"{method}\",\"params\":{params}}}'\n"
    )
}

fn event(seq: i64, kind: &str, data: &str) -> String {
    notify(
        "session.event",
        &format!(
            r#"{{"sessionId":"s","event":{{"type":"{kind}","seq":{seq},"time":1,"data":{data}}}}}"#
        ),
    )
}

fn proof() -> String {
    [
        event(
            1,
            "agent/inbox/spliced",
            r#"{"target":"next-turn","start":0,"inserted":[{"id":"receipt","role":"user","content":[],"source":{"kind":"user"}}]}"#,
        ),
        event(2, "turn/start", r#"{"turn":1}"#),
        event(3, "step/start", r#"{"turn":1,"step":1}"#),
        event(
            4,
            "user/message",
            r#"{"id":"receipt","role":"user","content":[],"source":{"kind":"user"}}"#,
        ),
    ]
    .concat()
}

fn answer(result: &str) -> String {
    format!("printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,{result}}}\\n' \"$id\"\n")
}

fn receipt() -> String {
    answer(r#""result":{"messageId":"receipt"}"#)
}

impl Fixture {
    fn new() -> Self {
        let serial = SPAWNING.lock().unwrap_or_else(|poison| poison.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "oxap-deepseek-submit-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self {
            _serial: serial,
            dir,
        }
    }

    fn open(&self, on_prompt: &str) -> Arc<Session> {
        self.adapter(on_prompt)
            .open(OpenRequest {
                session_id: "s".into(),
                participant: Participant {
                    id: "user".into(),
                    ..Participant::default()
                },
                ..OpenRequest::default()
            })
            .map(Arc::new)
            .unwrap()
    }

    fn adapter(&self, on_prompt: &str) -> Adapter {
        let dir = self.dir.to_string_lossy().into_owned();
        let executable = self.dir.join("runtime");
        std::os::unix::fs::symlink("/bin/sh", &executable).unwrap();
        let info = format!(
            r#"{{"serverInfo":{{"name":"{SERVER_NAME}","version":"{}"}}}}"#,
            *SERVER_VERSION
        );
        let script = format!(
            r#"if [ "$1" = --patch ]; then cat "$2" >> "{dir}/patches"; fi
while read line; do
printf '%s\n' "$line" >> "{dir}/wire"
id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
case "$line" in
*'"method":"initialize"'*'"model":"nope"'*) printf '{{"jsonrpc":"2.0","id":%s,"error":{{"code":-32000,"message":"no such model"}}}}\n' "$id"; exit 0 ;;
*'"method":"initialize"'*'"model":"late"'*) old=$(cat "{dir}/pid"); kill "$old"; n=0; while kill -0 "$old" 2>/dev/null && [ $n -lt 100 ]; do sleep 0.01; n=$((n+1)); done; sleep 0.2; printf '{{"jsonrpc":"2.0","id":%s,"result":{info}}}\n' "$id" ;;
*'"method":"initialize"'*) printf '%s' "$$" > "{dir}/pid"; printf '{{"jsonrpc":"2.0","id":%s,"result":{info}}}\n' "$id" ;;
*'"method":"session/prompt"'*)
{on_prompt};;
*'"method":"shutdown"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"; exit 0 ;;
esac
done"#
        );
        Adapter::new(Config {
            process: ProcessConfig {
                path: executable.to_string_lossy().into_owned(),
                args: vec!["-c".into(), script, "sh".into()],
                dir,
                env: Some(vec!["PATH=/usr/bin:/bin".into()]),
                shutdown_timeout: Some(Duration::from_secs(2)),
                ..ProcessConfig::default()
            },
            provider: "deepseek".into(),
            model: "m".into(),
            runtime: Runtime::new(|| 42, |kind| format!("{kind}-minted")),
            native_session_id: Some(|id: &str| id.to_owned()),
            ..Config::default()
        })
        .unwrap()
    }

    fn until_released(&self) -> String {
        let dir = self.dir.display();
        format!(
            "n=0; until [ -f \"{dir}/release\" ] || [ ! -d \"{dir}\" ] || [ $n -ge 200 ]; do sleep 0.05; n=$((n+1)); done\n"
        )
    }

    fn held_until_released(&self) -> String {
        self.until_released() + "exit 0\n"
    }

    fn wait_for(&self, name: &str) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !self.dir.join(name).exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(self.dir.join(name).exists(), "{name} never appeared");
    }

    fn release(&self) {
        std::fs::write(self.dir.join("release"), "").unwrap();
    }

    fn prompts(&self) -> Vec<Value> {
        self.wire()
            .into_iter()
            .filter(|frame| frame["method"] == "session/prompt")
            .collect()
    }

    fn wire(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.join("wire"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect()
    }
}

fn hello(session: &str) -> MessageSubmitRequest {
    MessageSubmitRequest {
        session_id: session.into(),
        messages: vec![Message {
            id: Some("m1".into()),
            role: MessageRole::USER,
            content: MessageContent::from_text("hello"),
            ..Message::default()
        }],
        ..MessageSubmitRequest::default()
    }
}

fn submit(
    session: &Arc<Session>,
    request: MessageSubmitRequest,
) -> Result<(MessageSubmitResponse, EventStream), Error> {
    let (send, outcome) = std::sync::mpsc::channel();
    let session = session.clone();
    std::thread::spawn(move || {
        let _ = send.send(session.submit(request));
    });
    outcome
        .recv_timeout(Duration::from_secs(5))
        .expect("submit neither admitted nor refused the run")
}

fn harness(error: Error) -> String {
    match error {
        Error::Harness(text) => text,
        other => panic!("not a harness error: {other:?}"),
    }
}

#[test]
fn submit_refuses_another_sessions_id_and_a_closed_session() {
    let fixture = Fixture::new();
    let session = fixture.open(&receipt());
    assert_eq!(submit(&session, hello("t")).err(), Some(Error::RunNotFound));
    session.close().unwrap();
    assert_eq!(
        submit(&session, hello("s")).err(),
        Some(Error::SessionClosed)
    );
    assert!(fixture.prompts().is_empty());
}

#[test]
fn a_prompt_the_runtime_refuses_fails_submit_and_leaves_the_session_idle() {
    let fixture = Fixture::new();
    let session = fixture.open(&answer(r#""error":{"code":-32000,"message":"busy"}"#));
    let refused = harness(submit(&session, hello("s")).err().unwrap());
    assert!(refused.contains("busy"), "{refused}");
    assert_eq!(session.state().unwrap().status, SessionStatus::IDLE);
}

#[test]
fn a_prompt_response_without_a_message_id_retires_the_session() {
    let fixture = Fixture::new();
    let session = fixture.open(&answer(r#""result":{}"#));
    assert_eq!(
        harness(submit(&session, hello("s")).err().unwrap()),
        "deepseek adapter: invalid native protocol observation: prompt response omitted messageId"
    );
    assert_eq!(session.state().err(), Some(Error::SessionClosed));
}

fn settles_closed(session: &Session) -> bool {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if session.state().err() == Some(Error::SessionClosed) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn a_runtime_that_exits_while_the_prompt_is_pending_fails_submit() {
    let fixture = Fixture::new();
    let session = fixture.open("exit 0\n");
    assert!(submit(&session, hello("s")).is_err());
    assert!(settles_closed(&session), "{:?}", session.state());
}

#[test]
fn a_notification_while_the_prompt_is_pending_does_not_retire_the_session() {
    let fixture = Fixture::new();
    let reply = event(1, "turn/start", r#"{"turn":1}"#)
        + &answer(r#""error":{"code":-32000,"message":"busy"}"#);
    let session = fixture.open(&reply);
    let refused = harness(submit(&session, hello("s")).err().unwrap());
    assert!(refused.contains("busy"), "{refused}");
    assert_eq!(session.state().unwrap().status, SessionStatus::IDLE);
}

type Submitted = Result<(MessageSubmitResponse, EventStream), Error>;

fn pending(fixture: &Fixture, session: &Arc<Session>) -> std::sync::mpsc::Receiver<Submitted> {
    let (send, first) = std::sync::mpsc::channel();
    let session = session.clone();
    std::thread::spawn(move || {
        let _ = send.send(session.submit(hello("s")));
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while fixture.prompts().is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(fixture.prompts().len(), 1);
    first
}

#[test]
fn a_close_is_refused_and_a_second_submit_waits_while_the_prompt_is_pending() {
    let fixture = Fixture::new();
    let session = fixture.open(&fixture.held_until_released());
    let first = pending(&fixture, &session);
    assert_eq!(session.close().err(), Some(Error::RunActive));
    let (send, second) = std::sync::mpsc::channel();
    {
        let session = session.clone();
        std::thread::spawn(move || {
            let _ = send.send(session.submit(hello("s")));
        });
    }
    assert!(second.recv_timeout(Duration::from_millis(200)).is_err());
    fixture.release();
    assert!(first
        .recv_timeout(Duration::from_secs(5))
        .expect("the released submit did not return")
        .is_err());
    assert!(second
        .recv_timeout(Duration::from_secs(5))
        .expect("the second submit did not return")
        .is_err());
}

#[test]
fn close_is_refused_after_the_runtime_answers_the_prompt_with_its_receipt() {
    let fixture = Fixture::new();
    let answered = format!("touch \"{}/answered\"\n", fixture.dir.display());
    let session = fixture.open(&(receipt() + &answered + &fixture.held_until_released()));
    let first = pending(&fixture, &session);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !fixture.dir.join("answered").exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(fixture.dir.join("answered").exists());
    assert_eq!(session.close().err(), Some(Error::RunActive));
    fixture.release();
    assert!(first
        .recv_timeout(Duration::from_secs(5))
        .expect("the released submit did not return")
        .is_err());
}

#[test]
fn a_status_for_another_session_before_the_receipt_fails_submit() {
    let fixture = Fixture::new();
    let foreign = notify(
        "session.status",
        r#"{"sessionId":"other","status":"running"}"#,
    );
    let session = fixture.open(&(foreign + &receipt()));
    assert_eq!(
        harness(submit(&session, hello("s")).err().unwrap()),
        "deepseek adapter: invalid native protocol observation: session.status for foreign session"
    );
    assert_eq!(session.state().unwrap().status, SessionStatus::IDLE);
    session.close().unwrap();
}

#[test]
fn an_event_for_another_session_after_the_receipt_fails_submit() {
    let fixture = Fixture::new();
    let foreign = notify(
        "session.event",
        r#"{"sessionId":"other","event":{"type":"turn/start","seq":1,"time":1,"data":{"turn":1}}}"#,
    );
    let session = fixture.open(&(receipt() + &foreign));
    assert_eq!(
        harness(submit(&session, hello("s")).err().unwrap()),
        "deepseek adapter: invalid native protocol observation: session.event for foreign session"
    );
    assert_eq!(session.state().unwrap().status, SessionStatus::IDLE);
    session.close().unwrap();
}

#[test]
fn a_foreign_or_recursive_subagent_before_the_receipt_fails_submit() {
    let fixture = Fixture::new();
    let recursive = notify(
        "subagent.started",
        r#"{"parentSessionId":"s","childSessionId":"s"}"#,
    );
    let session = fixture.open(&(recursive + &receipt()));
    assert_eq!(
        harness(submit(&session, hello("s")).err().unwrap()),
        "deepseek adapter: invalid native protocol observation: foreign or recursive subagent"
    );
}

#[test]
fn a_second_submit_waits_for_the_first_prompt_and_keeps_its_own_run() {
    let fixture = Fixture::new();
    let dir = fixture.dir.display().to_string();
    let first = format!("touch \"{dir}/first\"\n")
        + &notify(
            "session.status",
            r#"{"sessionId":"other","status":"running"}"#,
        )
        + &format!("touch \"{dir}/foreign\"\n")
        + &fixture.until_released()
        + &answer(r#""error":{"code":-32000,"message":"first refused"}"#);
    let second = receipt() + "exit 0\n";
    let session = fixture.open(&format!(
        "if [ -f \"{dir}/first\" ]; then\n{second}else\n{first}fi\n"
    ));
    let first = pending(&fixture, &session);
    fixture.wait_for("foreign");
    std::thread::sleep(Duration::from_millis(200));
    let (send, second) = std::sync::mpsc::channel();
    {
        let session = session.clone();
        std::thread::spawn(move || {
            let _ = send.send(session.submit(hello("s")));
        });
    }
    std::thread::sleep(Duration::from_millis(200));
    fixture.release();
    let first = harness(
        first
            .recv_timeout(Duration::from_secs(5))
            .expect("the first submit did not return")
            .err()
            .unwrap(),
    );
    assert!(first.contains("first refused"), "{first}");
    let second = harness(
        second
            .recv_timeout(Duration::from_secs(5))
            .expect("the second submit did not return")
            .err()
            .unwrap(),
    );
    assert!(!second.contains("first refused"), "{second}");
    assert!(
        second.starts_with("deepseek adapter: invalid native protocol observation: "),
        "{second}"
    );
}

#[test]
fn submit_admits_the_run_once_the_runtime_proves_the_turn() {
    let fixture = Fixture::new();
    let session = fixture.open(&(receipt() + &proof()));
    let (response, mut stream) = submit(&session, hello("s")).unwrap();
    assert!(response.accepted);
    assert_eq!(response.session_id.as_str(), "s");
    assert_eq!(response.submission_id.as_str(), "receipt");
    assert_eq!(response.requested_delivery, RequestedDeliveryMode::AUTO);
    assert_eq!(response.effective_delivery, EffectiveDeliveryMode::START);
    assert_eq!(response.delivery_resolution, "session_idle");
    assert_eq!(response.admission, Admission::STARTED);
    assert_eq!(
        response.run_id.as_ref().map(|id| id.as_str()),
        Some("run-minted")
    );
    assert_eq!(response.status, RunStatus::RUNNING);
    assert_eq!(response.model_id, "m");
    assert_eq!(response.message_ids, ["m1".into()]);
    let prompts = fixture.prompts();
    assert_eq!(
        prompts[0]["params"],
        serde_json::json!({"sessionId":"s","contentBlocks":[{"type":"text","text":"hello"}]})
    );
    let started = testkit::next(&mut stream, Duration::from_secs(5));
    assert_eq!(started.envelope_type, EnvelopeType::RUN_STARTED);
    assert_eq!(started.sequence, Some(1));
    assert_eq!(started.timestamp_ms, Some(42));
    assert_eq!(started.session_id.as_ref().map(|id| id.as_str()), Some("s"));
    assert_eq!(
        started.run_id.as_ref().map(|id| id.as_str()),
        Some("run-minted")
    );
    assert_eq!(
        started.capability_revision.as_deref(),
        Some(pin().capability_revision.as_str())
    );
    let payload: RunStartedPayload = started.decode_payload().unwrap();
    assert_eq!(payload.status, RunStatus::RUNNING);
    assert_eq!(payload.model_id, "m");
    assert_eq!(payload.started_at_ms, 42);
    let state = session.state().unwrap();
    assert_eq!(state.status, SessionStatus::RUNNING);
    assert_eq!(
        state.active_run_id.as_ref().map(|id| id.as_str()),
        Some("run-minted")
    );
    assert_eq!(state.transcript_cursor, "1");
    assert_eq!(submit(&session, hello("s")).err(), Some(Error::RunActive));
}

#[test]
fn notifications_ahead_of_the_prompt_response_still_admit_the_run() {
    let fixture = Fixture::new();
    let session = fixture.open(&(proof() + &receipt()));
    let (response, _) = submit(&session, hello("s")).unwrap();
    assert_eq!(response.admission, Admission::STARTED);
}

#[test]
fn a_turn_that_ends_without_ownership_proof_fails_submit() {
    let fixture = Fixture::new();
    let turn = [
        event(1, "turn/start", r#"{"turn":1}"#),
        event(2, "step/start", r#"{"turn":1,"step":1}"#),
        event(
            3,
            "user/message",
            r#"{"id":"receipt","role":"user","content":[],"source":{"kind":"user"}}"#,
        ),
        event(4, "turn/end", r#"{"turn":1,"reason":{"kind":"completed"}}"#),
    ]
    .concat();
    let session = fixture.open(&(receipt() + &turn));
    assert_eq!(
        harness(submit(&session, hello("s")).err().unwrap()),
        "deepseek adapter: invalid native protocol observation: submission ownership proof failed"
    );
    assert_eq!(session.state().unwrap().status, SessionStatus::IDLE);
}

#[test]
fn a_native_sequence_that_goes_backwards_before_admission_fails_submit() {
    let fixture = Fixture::new();
    let replayed = [
        event(2, "turn/start", r#"{"turn":1}"#),
        event(2, "step/start", r#"{"turn":1,"step":1}"#),
    ]
    .concat();
    let session = fixture.open(&(receipt() + &replayed));
    assert_eq!(
        harness(submit(&session, hello("s")).err().unwrap()),
        "deepseek adapter: invalid native protocol observation: non-monotonic native event sequence"
    );
}

#[test]
fn close_is_refused_while_a_run_is_running_and_dropping_the_session_shuts_it_down() {
    let fixture = Fixture::new();
    let pid = format!("printf '%s' $$ > \"{}/pid\"\n", fixture.dir.display());
    let session = fixture.open(&(pid + &receipt() + &proof()));
    let (_, _stream) = submit(&session, hello("s")).unwrap();
    assert_eq!(session.close().err(), Some(Error::RunActive));
    drop(session);
    let pid = std::fs::read_to_string(fixture.dir.join("pid")).unwrap();
    let alive = std::process::Command::new("/bin/kill")
        .args(["-0", &pid])
        .output()
        .unwrap()
        .status
        .success();
    assert!(!alive, "runtime {pid} outlived its dropped session");
}

fn fails_after_admission(fixture: &Fixture, violation: &str) -> (Arc<Session>, RunFailedPayload) {
    let session = fixture.open(&(receipt() + &proof() + &fixture.until_released() + violation));
    let (response, mut stream) = submit(&session, hello("s")).unwrap();
    let started = testkit::next(&mut stream, Duration::from_secs(5));
    assert_eq!(started.envelope_type, EnvelopeType::RUN_STARTED);
    fixture.release();
    let failed = testkit::next(&mut stream, Duration::from_secs(5));
    assert_eq!(failed.envelope_type, EnvelopeType::RUN_FAILED);
    assert_eq!(failed.sequence, Some(2));
    assert_eq!(failed.run_id, response.run_id);
    let payload: RunFailedPayload = failed.decode_payload().unwrap();
    assert_eq!(payload.session_id.as_str(), "s");
    assert_eq!(payload.run_id.as_str(), "run-minted");
    (session, payload)
}

#[test]
fn a_violation_after_admission_fails_the_started_run_with_gos_code_and_frees_the_session() {
    let cases = [
        (
            event(5, "turn/end", r#"{"turn":1,"reason":{"kind":"completed"}}"#)
                .replace(r#""sessionId":"s""#, r#""sessionId":"other""#),
            "deepseek_session_mismatch",
            "session.event for foreign session",
        ),
        (
            notify("session.status", r#"{"sessionId":"other","status":"idle"}"#),
            "deepseek_session_mismatch",
            "session.status for foreign session",
        ),
        (
            event(4, "turn/end", r#"{"turn":1,"reason":{"kind":"completed"}}"#),
            "deepseek_invalid_sequence",
            "non-monotonic native event sequence",
        ),
        (
            notify(
                "subagent.started",
                r#"{"parentSessionId":"other","childSessionId":"c"}"#,
            ),
            "deepseek_external_activity",
            "foreign or recursive subagent",
        ),
    ];
    for (violation, code, message) in cases {
        let fixture = Fixture::new();
        let (session, payload) = fails_after_admission(&fixture, &violation);
        assert_eq!(payload.error.code, code, "{violation}");
        assert_eq!(payload.error.message, message, "{violation}");
        assert_eq!(payload.settled_by, "", "{violation}");
        let state = session.state().unwrap();
        assert_eq!(state.status, SessionStatus::IDLE, "{violation}");
        assert_eq!(state.active_run_id, None, "{violation}");
        assert_eq!(state.transcript_cursor, "2", "{violation}");
        session.close().unwrap();
    }
}

#[test]
fn a_reverse_request_after_admission_fails_the_started_run_and_retires_the_session() {
    let fixture = Fixture::new();
    let request = r#"printf '%s\n' '{"jsonrpc":"2.0","id":"r1","method":"session/permission","params":{}}'
"#;
    let (session, payload) = fails_after_admission(&fixture, request);
    assert_eq!(payload.error.code, "deepseek_external_activity");
    assert_eq!(payload.error.message, "reverse request");
    assert!(settles_closed(&session));
    session.close().unwrap();
}

#[test]
fn a_runtime_that_exits_after_admission_fails_the_started_run_as_inferred() {
    let fixture = Fixture::new();
    let (session, payload) = fails_after_admission(&fixture, "exit 0\n");
    assert_eq!(payload.error.code, "deepseek_process_exit");
    assert_eq!(payload.settled_by, SETTLED_BY_INFERRED);
    assert!(settles_closed(&session));
    session.close().unwrap();
}

fn reply(seq: i64, step: i64) -> String {
    event(
        seq,
        "assistant/message",
        &format!(
            r#"{{"turn":1,"step":{step},"message":{{"id":"a","role":"assistant","content":[{{"type":"text","text":"hi"}}],"source":{{"kind":"model","provider":"p","model":"m"}}}},"stream":[{{"type":"chunk","time":0,"chunk":{{"type":"text-delta","index":0,"text":"h"}}}},{{"type":"chunk","time":5,"chunk":{{"type":"text-delta","index":0,"text":"i"}}}}],"usage":{{"inputTokens":3,"outputTokens":2}}}}"#
        ),
    )
}

fn turn_end(seq: i64, turn: i64, kind: &str) -> String {
    event(
        seq,
        "turn/end",
        &format!(r#"{{"turn":{turn},"reason":{{"kind":"{kind}"}}}}"#),
    )
}

fn idle() -> String {
    notify("session.status", r#"{"sessionId":"s","status":"idle"}"#)
}

#[test]
fn a_completed_turn_that_goes_idle_after_submit_returns_completes_the_run() {
    let fixture = Fixture::new();
    let tail = reply(5, 1)
        + &event(6, "step/end", r#"{"turn":1,"step":1}"#)
        + &turn_end(7, 1, "completed")
        + &idle();
    let session = fixture.open(&(receipt() + &proof() + &fixture.until_released() + &tail));
    let (response, mut stream) = submit(&session, hello("s")).unwrap();
    fixture.release();
    let envelopes = testkit::drain(&mut stream, Duration::from_secs(5));
    let kinds: Vec<_> = envelopes.iter().map(|e| e.envelope_type.clone()).collect();
    assert_eq!(
        kinds,
        [
            EnvelopeType::RUN_STARTED,
            EnvelopeType::CONTENT_DELTA,
            EnvelopeType::CONTENT_DELTA,
            EnvelopeType::RUN_COMPLETED
        ]
    );
    for (envelope, text) in envelopes[1..3].iter().zip(["h", "i"]) {
        let delta: ContentDeltaPayload = envelope.decode_payload().unwrap();
        assert_eq!(delta.part.text, text);
        assert_eq!(delta.message_id, Some("message-minted".into()));
    }
    let completed = &envelopes[3];
    assert_eq!(completed.sequence, Some(4));
    assert_eq!(completed.run_id, response.run_id);
    let payload: RunCompletedPayload = completed.decode_payload().unwrap();
    assert_eq!(payload.stop_reason, "completed");
    assert_eq!(payload.final_response.id, Some("message-minted".into()));
    assert_eq!(payload.final_response.role, MessageRole::ASSISTANT);
    assert_eq!(payload.final_response.content.text().as_deref(), Some("hi"));
    let usage = payload.usage.unwrap();
    assert_eq!(
        (usage.input_tokens, usage.output_tokens, usage.total_tokens),
        (Some(3), Some(2), Some(5))
    );
    let state = session.state().unwrap();
    assert_eq!(state.status, SessionStatus::IDLE);
    assert_eq!(state.active_run_id, None);
    assert_eq!(state.transcript_cursor, "4");
    session.close().unwrap();
}

#[test]
fn a_completed_turn_stays_running_until_the_runtime_reports_idle() {
    let fixture = Fixture::new();
    let tail = reply(5, 1) + &turn_end(6, 1, "completed");
    let session = fixture.open(&(receipt() + &proof() + &fixture.until_released() + &tail));
    let (_, mut stream) = submit(&session, hello("s")).unwrap();
    fixture.release();
    let kinds: Vec<_> = (0..3)
        .map(|_| testkit::next(&mut stream, Duration::from_secs(5)).envelope_type)
        .collect();
    assert_eq!(
        kinds,
        [
            EnvelopeType::RUN_STARTED,
            EnvelopeType::CONTENT_DELTA,
            EnvelopeType::CONTENT_DELTA
        ]
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(session.state().unwrap().status, SessionStatus::RUNNING);
    assert_eq!(session.close().err(), Some(Error::RunActive));
}

#[test]
fn a_turn_that_does_not_complete_fails_the_run_with_its_kind() {
    let error = r#""error":{"code":"TOOL_ACTIVATION_FAILED","message":"synthetic tool activation failure"},"#;
    let aborted = r#""reason":{"kind":"user"},"#;
    for (kind, extra) in [
        ("blocked", ""),
        ("max-tokens", ""),
        ("interrupted", ""),
        ("error", error),
        ("aborted", aborted),
    ] {
        let fixture = Fixture::new();
        let end = turn_end(5, 1, kind).replace(r#"{"kind""#, &format!(r#"{{{extra}"kind""#));
        let (session, payload) = fails_after_admission(&fixture, &(end + &idle()));
        assert_eq!(payload.error.code, format!("deepseek_{kind}"));
        assert_eq!(payload.error.message, format!("native turn ended: {kind}"));
        session.close().unwrap();
    }
}

#[test]
fn a_completed_turn_without_an_assistant_message_fails_the_run() {
    let fixture = Fixture::new();
    let (session, payload) =
        fails_after_admission(&fixture, &(turn_end(5, 1, "completed") + &idle()));
    assert_eq!(payload.error.code, "deepseek_missing_final_message");
    assert_eq!(
        payload.error.message,
        "completed turn omitted assistant message"
    );
    session.close().unwrap();
}

#[test]
fn an_event_that_breaks_the_turn_grammar_fails_the_run() {
    let cases = [
        (reply(5, 2), "event outside open owned step"),
        (
            event(5, "step/end", r#"{"turn":1,"step":2}"#),
            "invalid step end",
        ),
        (
            event(5, "step/start", r#"{"turn":1,"step":1}"#),
            "invalid step start",
        ),
        (
            event(5, "turn/start", r#"{"turn":2}"#),
            "overlapping foreign turn",
        ),
        (turn_end(5, 2, "completed"), "invalid turn end"),
    ];
    for (violation, message) in cases {
        let fixture = Fixture::new();
        let (session, payload) = fails_after_admission(&fixture, &violation);
        assert_eq!(
            payload.error.code, "deepseek_invalid_grammar",
            "{violation}"
        );
        assert_eq!(payload.error.message, message, "{violation}");
        session.close().unwrap();
    }
}

#[test]
fn a_completed_turn_whose_usage_sums_past_i64_max_still_completes_the_run() {
    let fixture = Fixture::new();
    let large = reply(5, 1).replace(
        r#""inputTokens":3"#,
        &format!(r#""inputTokens":{}"#, i64::MAX),
    );
    assert_ne!(large, reply(5, 1));
    let tail = large + &turn_end(6, 1, "completed") + &idle();
    let session = fixture.open(&(receipt() + &proof() + &fixture.until_released() + &tail));
    let (_, mut stream) = submit(&session, hello("s")).unwrap();
    fixture.release();
    let completed = (0..4)
        .map(|_| testkit::next(&mut stream, Duration::from_secs(5)))
        .last()
        .unwrap();
    assert_eq!(completed.envelope_type, EnvelopeType::RUN_COMPLETED);
    let usage = completed
        .decode_payload::<RunCompletedPayload>()
        .unwrap()
        .usage
        .unwrap();
    assert_eq!(usage.input_tokens, Some(i64::MAX as u64));
    assert_eq!(usage.total_tokens, Some(i64::MAX as u64 + 2));
    session.close().unwrap();
}

fn kinds(stream: &mut EventStream, count: usize) -> Vec<EnvelopeType> {
    (0..count)
        .map(|_| testkit::next(stream, Duration::from_secs(5)).envelope_type)
        .collect()
}

#[test]
fn a_turn_that_ends_before_its_receipt_is_handled_is_replayed_and_completes_the_run() {
    let fixture = Fixture::new();
    let turn = reply(5, 1) + &turn_end(6, 1, "completed") + &idle();
    let session = fixture.open(&(proof() + &turn + &receipt()));
    let (_, mut stream) = submit(&session, hello("s")).unwrap();
    assert_eq!(
        kinds(&mut stream, 4),
        [
            EnvelopeType::RUN_STARTED,
            EnvelopeType::CONTENT_DELTA,
            EnvelopeType::CONTENT_DELTA,
            EnvelopeType::RUN_COMPLETED
        ]
    );
    assert_eq!(session.state().unwrap().status, SessionStatus::IDLE);
    session.close().unwrap();
}

#[test]
fn an_idle_status_buffered_before_the_turn_ended_does_not_settle_the_replayed_run() {
    let fixture = Fixture::new();
    let turn = idle() + &reply(5, 1) + &turn_end(6, 1, "completed");
    let session = fixture.open(&(proof() + &turn + &receipt()));
    let (_, mut stream) = submit(&session, hello("s")).unwrap();
    assert_eq!(
        kinds(&mut stream, 3),
        [
            EnvelopeType::RUN_STARTED,
            EnvelopeType::CONTENT_DELTA,
            EnvelopeType::CONTENT_DELTA
        ]
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(session.state().unwrap().status, SessionStatus::RUNNING);
    assert_eq!(session.close().err(), Some(Error::RunActive));
}

fn tool_call(seq: i64, call: &str) -> String {
    event(
        seq,
        "tool/call",
        &format!(
            r#"{{"turn":1,"step":1,"callId":"{call}","name":"read","arguments":"{{\"path\":\"a\"}}"}}"#
        ),
    )
}

fn tool_result(seq: i64, call: &str, error: &str) -> String {
    event(
        seq,
        "tool/result",
        &format!(
            r#"{{"turn":1,"step":1,"message":{{"id":"t1","role":"tool","content":[{{"type":"text","text":"ok"}}],"source":{{"kind":"tool","callId":"{call}"}},"toolCallId":"{call}"}}{error}}}"#
        ),
    )
}

fn tool_reply(seq: i64) -> String {
    event(
        seq,
        "assistant/message",
        r#"{"turn":1,"step":2,"message":{"id":"a","role":"assistant","content":[{"type":"tool-call","id":"c1","name":"read","arguments":"{}"},{"type":"text","text":"hi"}],"source":{"kind":"model","provider":"p","model":"m"}},"stream":[]}"#,
    )
}

fn run_after_admission(
    fixture: &Fixture,
    tail: &str,
    count: usize,
) -> (Arc<Session>, Vec<oxap_protocol::Envelope>) {
    let session = fixture.open(&(receipt() + &proof() + &fixture.until_released() + tail));
    let (_, mut stream) = submit(&session, hello("s")).unwrap();
    fixture.release();
    let envelopes = (0..count)
        .map(|_| testkit::next(&mut stream, Duration::from_secs(5)))
        .collect();
    (session, envelopes)
}

#[test]
fn a_tool_call_streams_as_requested_started_and_completed_and_the_final_message_cites_it() {
    let fixture = Fixture::new();
    let tail = tool_call(5, "c1")
        + &tool_result(6, "c1", "")
        + &event(7, "step/end", r#"{"turn":1,"step":1}"#)
        + &event(8, "step/start", r#"{"turn":1,"step":2}"#)
        + &tool_reply(9)
        + &turn_end(10, 1, "completed")
        + &idle();
    let (session, envelopes) = run_after_admission(&fixture, &tail, 5);
    let kinds: Vec<_> = envelopes.iter().map(|e| e.envelope_type.clone()).collect();
    assert_eq!(
        kinds,
        [
            EnvelopeType::RUN_STARTED,
            EnvelopeType::ACTION_CALL_REQUESTED,
            EnvelopeType::ACTION_CALL_STARTED,
            EnvelopeType::ACTION_CALL_COMPLETED,
            EnvelopeType::RUN_COMPLETED
        ]
    );
    let requested: ActionCallPayload = envelopes[1].decode_payload().unwrap();
    assert_eq!(requested.tool_call_id.as_str(), "tool-call-minted");
    assert_eq!(requested.name, "read");
    assert_eq!(
        requested.arguments_json.as_ref().map(|raw| raw.get()),
        Some(r#"{"path":"a"}"#)
    );
    assert_eq!(
        requested.requested_by.as_ref().map(|id| id.as_str()),
        Some("deepseek.harness")
    );
    assert_eq!(requested.execution_owner.as_str(), "deepseek-harness");
    assert_eq!(envelopes[1].tool_call_id, Some("tool-call-minted".into()));
    assert_eq!(envelopes[1].in_reply_to, None);
    let started: ActionCallPayload = envelopes[2].decode_payload().unwrap();
    assert!(started.arguments_json.is_none());
    assert_eq!(envelopes[2].in_reply_to, Some(envelopes[1].id.clone()));
    let completed: ActionCallPayload = envelopes[3].decode_payload().unwrap();
    assert_eq!(
        completed.result.as_ref().map(|raw| raw.get()),
        Some(r#"[{"type":"text","text":"ok"}]"#)
    );
    assert_eq!(envelopes[3].in_reply_to, Some(envelopes[2].id.clone()));
    assert_eq!(envelopes[3].tool_call_id, Some("tool-call-minted".into()));
    let done: RunCompletedPayload = envelopes[4].decode_payload().unwrap();
    let parts = done.final_response.content.parts().unwrap();
    assert_eq!(parts[0].tool_call_id, Some("tool-call-minted".into()));
    assert_eq!(parts[0].name, "read");
    assert_eq!(parts[1].text, "hi");
    session.close().unwrap();
}

#[test]
fn a_tool_result_with_an_error_fails_the_call_with_its_reason() {
    let fixture = Fixture::new();
    let error = r#","error":{"name":"ToolFailed","code":"tool_error","reason":"boom"}"#;
    let tail = tool_call(5, "c1") + &tool_result(6, "c1", error);
    let (session, envelopes) = run_after_admission(&fixture, &tail, 4);
    assert_eq!(envelopes[3].envelope_type, EnvelopeType::ACTION_CALL_FAILED);
    assert_eq!(envelopes[3].in_reply_to, Some(envelopes[2].id.clone()));
    let failed: ActionCallPayload = envelopes[3].decode_payload().unwrap();
    let failure = failed.error.unwrap();
    assert_eq!(
        (failure.code.as_str(), failure.message.as_str()),
        ("tool_error", "boom")
    );
    assert_eq!(
        failure.details.get("name"),
        Some(&Value::from("ToolFailed"))
    );
    assert!(failed.result.is_none());
    drop(session);
}

#[test]
fn a_run_that_fails_with_a_tool_still_open_fails_the_tool_first() {
    let fixture = Fixture::new();
    let foreign = notify("session.status", r#"{"sessionId":"other","status":"idle"}"#);
    let (session, envelopes) = run_after_admission(&fixture, &(tool_call(5, "c1") + &foreign), 5);
    assert_eq!(envelopes[3].envelope_type, EnvelopeType::ACTION_CALL_FAILED);
    let open: ActionCallPayload = envelopes[3].decode_payload().unwrap();
    let failure = open.error.unwrap();
    assert_eq!(failure.code, "incomplete_tool");
    assert_eq!(
        failure.message,
        "turn settled with an unfinished deepseek tool"
    );
    assert!(open.arguments_json.is_none());
    assert_eq!(envelopes[3].in_reply_to, Some(envelopes[2].id.clone()));
    assert_eq!(envelopes[4].envelope_type, EnvelopeType::RUN_FAILED);
    session.close().unwrap();
}

#[test]
fn a_duplicate_tool_call_or_an_unmatched_result_breaks_the_tool_lifecycle() {
    let cases = [
        (
            tool_call(5, "c1") + &tool_call(6, "c1"),
            4,
            "duplicate tool call",
        ),
        (tool_result(5, "c9", ""), 1, "unmatched tool result"),
    ];
    for (tail, failed_at, message) in cases {
        let fixture = Fixture::new();
        let (session, envelopes) = run_after_admission(&fixture, &tail, failed_at + 1);
        assert_eq!(
            envelopes[failed_at].envelope_type,
            EnvelopeType::RUN_FAILED,
            "{message}"
        );
        let payload: RunFailedPayload = envelopes[failed_at].decode_payload().unwrap();
        assert_eq!(payload.error.code, "deepseek_tool_lifecycle");
        assert_eq!(payload.error.message, message);
        session.close().unwrap();
    }
}

fn child_start(child: &str) -> String {
    notify(
        "subagent.started",
        &format!(r#"{{"parentSessionId":"s","childSessionId":"{child}"}}"#),
    )
}

fn child_end(child: &str, status: &str, stop: &str) -> String {
    notify(
        "subagent.finished",
        &format!(
            r#"{{"provider":"p","agentId":"g","parentSessionId":"s","childSessionId":"{child}","status":"{status}","stopReason":"{stop}"}}"#
        ),
    )
}

fn settled_turn() -> String {
    reply(5, 1) + &turn_end(6, 1, "completed") + &idle()
}

fn still_running(session: &Session, envelopes: &[oxap_protocol::Envelope]) {
    assert_eq!(envelopes.len(), 3);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(session.state().unwrap().status, SessionStatus::RUNNING);
    assert_eq!(session.close().err(), Some(Error::RunActive));
}

#[test]
fn a_run_with_a_subagent_still_running_does_not_settle() {
    let fixture = Fixture::new();
    let (session, envelopes) =
        run_after_admission(&fixture, &(child_start("c") + &settled_turn()), 3);
    still_running(&session, &envelopes);
}

#[test]
fn a_run_completes_once_its_subagent_finishes() {
    let fixture = Fixture::new();
    let tail = child_start("c") + &settled_turn() + &child_end("c", "ok", "completed");
    let (session, envelopes) = run_after_admission(&fixture, &tail, 4);
    assert_eq!(envelopes[3].envelope_type, EnvelopeType::RUN_COMPLETED);
    session.close().unwrap();
}

#[test]
fn a_subagent_that_errs_or_runs_out_of_tokens_fails_the_run() {
    for (status, stop) in [("error", "error"), ("ok", "max-tokens")] {
        let fixture = Fixture::new();
        let tail = child_start("c") + &child_end("c", status, stop) + &settled_turn();
        let (session, envelopes) = run_after_admission(&fixture, &tail, 4);
        assert_eq!(
            envelopes[3].envelope_type,
            EnvelopeType::RUN_FAILED,
            "{status} {stop}"
        );
        let payload: RunFailedPayload = envelopes[3].decode_payload().unwrap();
        assert_eq!(payload.error.code, "deepseek_child_failed");
        assert_eq!(payload.error.message, "subagent failed");
        session.close().unwrap();
    }
}

#[test]
fn a_duplicate_subagent_start_or_an_unmatched_finish_breaks_the_child_lifecycle() {
    let cases = [
        (
            child_start("c") + &child_start("c"),
            "duplicate child start",
        ),
        (child_end("c", "ok", "completed"), "unmatched child finish"),
    ];
    for (violation, message) in cases {
        let fixture = Fixture::new();
        let (session, payload) = fails_after_admission(&fixture, &violation);
        assert_eq!(payload.error.code, "deepseek_child_lifecycle", "{message}");
        assert_eq!(payload.error.message, message);
        session.close().unwrap();
    }
}

#[test]
fn a_subagent_started_before_the_receipt_holds_the_replayed_run_open() {
    let fixture = Fixture::new();
    let early = proof() + &child_start("c") + &receipt();
    let session = fixture.open(&(early + &fixture.until_released() + &settled_turn()));
    let (_, mut stream) = submit(&session, hello("s")).unwrap();
    fixture.release();
    let envelopes: Vec<_> = (0..3)
        .map(|_| testkit::next(&mut stream, Duration::from_secs(5)))
        .collect();
    still_running(&session, &envelopes);
}

#[test]
fn a_subagent_finish_buffered_for_no_started_child_fails_the_replayed_run() {
    let fixture = Fixture::new();
    let early = proof() + &child_end("c", "ok", "completed") + &receipt();
    let session = fixture.open(&early);
    let (_, mut stream) = submit(&session, hello("s")).unwrap();
    let kinds = kinds(&mut stream, 2);
    assert_eq!(kinds, [EnvelopeType::RUN_STARTED, EnvelopeType::RUN_FAILED]);
    assert_eq!(session.state().unwrap().status, SessionStatus::IDLE);
    session.close().unwrap();
}

fn contract_submit(
    session: &Arc<Session>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Submitted> + Send + '_>> {
    oxap_adapter::Session::submit(
        &**session,
        SubmitRequest {
            request: hello("s"),
            envelope_id: "e1".into(),
        },
    )
}

fn journaled(session: &Session) -> Result<Vec<EnvelopeType>, Error> {
    let (_, mut replay) = session.resume(ResumeRequest {
        run_id: "run-minted".into(),
        after_sequence: 0,
    })?;
    Ok(testkit::drain(&mut replay, Duration::from_secs(5))
        .into_iter()
        .map(|envelope| envelope.envelope_type)
        .collect())
}

#[test]
fn dropping_submit_before_the_receipt_closes_the_connection_and_journals_no_run() {
    let fixture = Fixture::new();
    let dir = fixture.dir.display();
    let session = fixture.open(&format!(
        "touch \"{dir}/read\"\nif ! read more; then touch \"{dir}/eof\"; fi\nexit 0\n"
    ));
    let mut submitted = contract_submit(&session);
    let polled = futures::executor::block_on(futures::future::poll_immediate(&mut submitted));
    assert!(polled.is_none());
    fixture.wait_for("read");
    drop(submitted);
    fixture.wait_for("eof");
    assert!(settles_closed(&session), "{:?}", session.state());
    assert_eq!(
        submit(&session, hello("s")).err(),
        Some(Error::SessionClosed)
    );
    assert_eq!(journaled(&session).err(), Some(Error::RunNotFound));
    assert_eq!(fixture.prompts().len(), 1);
}

#[test]
fn dropping_submit_after_the_receipt_keeps_the_connection_and_the_run_still_completes() {
    let fixture = Fixture::new();
    let tail = proof()
        + &reply(5, 1)
        + &event(6, "step/end", r#"{"turn":1,"step":1}"#)
        + &turn_end(7, 1, "completed")
        + &idle();
    let session = fixture.open(&(receipt() + &fixture.until_released() + &tail));
    let mut submitted = contract_submit(&session);
    let polled = futures::executor::block_on(futures::future::poll_immediate(&mut submitted));
    assert!(polled.is_none());
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while fixture.prompts().is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(submit(&session, hello("s")).err(), Some(Error::RunActive));
    drop(submitted);
    fixture.release();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while journaled(&session).is_err() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        journaled(&session).unwrap(),
        [
            EnvelopeType::RUN_STARTED,
            EnvelopeType::CONTENT_DELTA,
            EnvelopeType::CONTENT_DELTA,
            EnvelopeType::RUN_COMPLETED
        ]
    );
    let state = session.state().unwrap();
    assert_eq!(state.status, SessionStatus::IDLE);
    assert_eq!(state.transcript_cursor, "4");
    assert_eq!(fixture.prompts().len(), 1);
    session.close().unwrap();
}

fn switch_request(session: &str, model: &str) -> SessionModelSwitchRequest {
    SessionModelSwitchRequest {
        session_id: session.into(),
        model_id: model.into(),
        ..SessionModelSwitchRequest::default()
    }
}

#[test]
fn a_switch_before_the_first_run_restarts_with_the_open_settings() {
    let fixture = Fixture::new();
    let compaction = CompactionPolicy {
        kind: CompactionKind::OFF,
        ..CompactionPolicy::default()
    };
    let session = fixture
        .adapter("")
        .open(OpenRequest {
            session_id: "s".into(),
            reasoning_level: ReasoningLevel::HIGH,
            compaction_policy: Some(compaction.clone()),
            ..OpenRequest::default()
        })
        .unwrap();
    let switcher = session.model_switcher().expect("DeepSeek model switcher");
    let (response, state) =
        futures::executor::block_on(switcher.switch_model(switch_request("s", "other"))).unwrap();
    assert_eq!(response.model_id, "other");
    assert_eq!(response.previous_model_id, "m");
    assert_eq!(
        session.state().unwrap().current_model_id,
        state.current_model_id
    );
    assert_eq!(state.current_model_id, "other");
    assert_eq!(state.status, SessionStatus::IDLE);
    assert_eq!(state.reasoning_level, ReasoningLevel::HIGH);
    assert_eq!(state.compaction_policy, Some(compaction));
    let (same, _) =
        futures::executor::block_on(switcher.switch_model(switch_request("s", "other"))).unwrap();
    assert_eq!(same.previous_model_id, "other");

    let wire = fixture.wire();
    assert_eq!(wire.len(), 3);
    assert_eq!(wire[0]["params"]["model"], "m");
    assert_eq!(wire[1]["params"]["model"], "other");
    assert_eq!(wire[1]["params"]["reasoningEffort"], "high");
    assert_eq!(wire[2]["method"], "shutdown");
    assert_eq!(
        std::fs::read_to_string(fixture.dir.join("patches")).unwrap(),
        "- id: compaction-basic\n  disabled: true\n".repeat(2)
    );
    session.close().unwrap();
}

#[test]
fn a_switch_is_unsatisfiable_during_a_run_and_after_it_completes() {
    let fixture = Fixture::new();
    let tail = reply(5, 1)
        + &event(6, "step/end", r#"{"turn":1,"step":1}"#)
        + &turn_end(7, 1, "completed")
        + &idle();
    let session = fixture.open(&(receipt() + &proof() + &fixture.until_released() + &tail));
    let (_, mut stream) = submit(&session, hello("s")).unwrap();
    let switcher = session.model_switcher().expect("DeepSeek model switcher");
    let assert_refused = || {
        let refused =
            futures::executor::block_on(switcher.switch_model(switch_request("s", "other")));
        assert!(matches!(refused, Err(Error::UnsupportedControl(control))
            if control.feature == FEATURE_SESSION_MODEL_SWITCH
                && control.reason == "unsatisfiable"
                && control.field == "model_id"));
    };
    assert_refused();
    fixture.release();
    assert_eq!(
        testkit::drain(&mut stream, Duration::from_secs(5))
            .last()
            .unwrap()
            .envelope_type,
        EnvelopeType::RUN_COMPLETED
    );
    assert_refused();
    assert!(futures::executor::block_on(switcher.switch_model(switch_request("s", "m"))).is_ok());
    assert_eq!(fixture.wire().len(), 2);
    assert_eq!(session.state().unwrap().current_model_id, "m");
    session.close().unwrap();
}

#[test]
fn a_switch_to_a_model_rejected_by_initialize_leaves_the_old_runtime_running() {
    let fixture = Fixture::new();
    let session = fixture.open(&(receipt() + &proof()));
    let switcher = session.model_switcher().expect("DeepSeek model switcher");
    let refused = futures::executor::block_on(switcher.switch_model(switch_request("s", "nope")));
    assert_eq!(refused.err(), Some(Error::ModelNotFound("nope".into())));
    assert_eq!(session.state().unwrap().current_model_id, "m");
    assert_eq!(submit(&session, hello("s")).unwrap().0.model_id, "m");
    let wire = fixture.wire();
    assert_eq!(wire[1]["params"]["model"], "nope");
    assert_eq!(wire[2]["method"], "session/prompt");
}

#[test]
fn a_switch_survives_the_old_runtime_exiting_while_the_new_one_starts() {
    let fixture = Fixture::new();
    let session = fixture.open(&(receipt() + &proof()));
    let switcher = session.model_switcher().expect("DeepSeek model switcher");
    let (response, _) =
        futures::executor::block_on(switcher.switch_model(switch_request("s", "late"))).unwrap();
    assert_eq!(response.model_id, "late");
    assert_eq!(session.state().unwrap().current_model_id, "late");
    assert_eq!(submit(&session, hello("s")).unwrap().0.model_id, "late");
    let wire = fixture.wire();
    assert_eq!(wire[1]["params"]["model"], "late");
    assert_eq!(wire[2]["method"], "session/prompt");
}

#[test]
fn a_switch_spawn_failure_is_reported_instead_of_model_not_found() {
    let fixture = Fixture::new();
    let session = fixture.open("");
    std::fs::remove_file(fixture.dir.join("runtime")).unwrap();
    let switcher = session.model_switcher().expect("DeepSeek model switcher");
    let refused = futures::executor::block_on(switcher.switch_model(switch_request("s", "other")));
    assert!(matches!(refused, Err(Error::Harness(detail)) if detail.contains("No such file")));
    assert_eq!(session.state().unwrap().current_model_id, "m");
    assert_eq!(fixture.wire().len(), 1);
}

#[test]
fn an_invalid_switch_is_refused_before_any_restart() {
    let fixture = Fixture::new();
    let session = fixture.open("");
    let switcher = session.model_switcher().expect("DeepSeek model switcher");
    let refused = futures::executor::block_on(switcher.switch_model(switch_request("s", "")));
    assert_eq!(refused.err(), Some(Error::InvalidSubmission));
    assert_eq!(fixture.wire().len(), 1);
}

#[test]
fn the_descriptor_advertises_model_switching_as_emulated() {
    let fixture = Fixture::new();
    let descriptor = fixture.adapter("").describe();
    let support = &descriptor.capabilities.features[FEATURE_SESSION_MODEL_SWITCH];
    assert_eq!(support.level, SupportLevel::EMULATED);
}
