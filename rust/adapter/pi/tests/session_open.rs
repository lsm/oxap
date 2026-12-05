#![cfg(unix)]

use std::path::Path;
use std::time::{Duration, Instant};

use futures::executor::block_on;
use oxap_adapter::{Adapter, Error, OpenRequest};
use oxap_adapter_pi::adapter::{Adapter as PiAdapter, Config};
use oxap_protocol::{Participant, SessionStatus, SupportLevel};
use tempfile::TempDir;

fn fixture(root: &TempDir, mode: &str) -> PiAdapter {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/session-open.sh");
    PiAdapter::new(Config {
        executable: "/bin/sh".into(),
        args: vec![script.to_str().unwrap().into()],
        environment: Some(vec![
            format!("PI_RPC_LOG={}", root.path().join("rpc.log").display()),
            format!("PI_RPC_MODE={mode}"),
            format!(
                "PI_RPC_FILE={}",
                root.path().join("a&b<c>\u{2028}\u{2029}.jsonl").display()
            ),
        ]),
        working_directory: root.path().to_str().unwrap().into(),
        ..Config::default()
    })
    .unwrap()
}

fn request() -> OpenRequest {
    OpenRequest {
        session_id: "public-session".into(),
        participant: Participant {
            id: "user".into(),
            ..Participant::default()
        },
        ..OpenRequest::default()
    }
}

fn commands(root: &TempDir) -> Vec<String> {
    std::fs::read_to_string(root.path().join("rpc.log"))
        .unwrap()
        .lines()
        .map(|line| {
            if line == "eof" {
                line.into()
            } else {
                serde_json::from_str::<serde_json::Value>(line).unwrap()["type"]
                    .as_str()
                    .unwrap()
                    .into()
            }
        })
        .collect()
}

#[test]
fn a_fresh_session_reports_its_model_and_closes_pi() {
    let root = TempDir::new().unwrap();
    let adapter = fixture(&root, "idle");
    let session = block_on(adapter.open(request())).unwrap();
    let state = block_on(session.state()).unwrap();
    assert_eq!(state.session_id.as_str(), "public-session");
    assert_eq!(state.status, SessionStatus::IDLE);
    assert_eq!(state.current_model_id, "fixture/fixture-model");
    assert!(state.active_run_id.is_none());

    block_on(session.close()).unwrap();
    block_on(session.close()).unwrap();
    assert_eq!(block_on(session.state()).unwrap_err(), Error::SessionClosed);
    assert_eq!(commands(&root), ["get_state", "get_state", "eof"]);
}

#[test]
fn opening_a_streaming_process_refuses_and_closes_it() {
    let root = TempDir::new().unwrap();
    let adapter = fixture(&root, "streaming");
    let error = block_on(adapter.open(request())).err().unwrap();
    assert!(error
        .to_string()
        .contains("initial state is already streaming"));
    assert_eq!(commands(&root), ["get_state", "eof"]);
}

#[test]
fn a_different_native_id_closes_the_session() {
    let root = TempDir::new().unwrap();
    let adapter = fixture(&root, "changed");
    let session = block_on(adapter.open(request())).unwrap();
    let error = block_on(session.state()).unwrap_err();
    assert!(error.to_string().contains("native session changed"));
    assert_eq!(block_on(session.state()).unwrap_err(), Error::SessionClosed);
    assert_eq!(commands(&root), ["get_state", "get_state", "eof"]);
}

#[test]
fn probe_only_advertises_the_session_operations_it_serves() {
    let root = TempDir::new().unwrap();
    let adapter = fixture(&root, "idle");
    let descriptor = block_on(adapter.probe()).unwrap();
    let features = descriptor.capabilities;
    for feature in [
        "session.open",
        "session.state",
        "session.message.submit",
        "session.message.delivery.auto",
    ] {
        assert_eq!(
            features.effective_support(feature).unwrap().level,
            SupportLevel::EMULATED
        );
    }
    assert_eq!(
        features.effective_support("run.streaming").unwrap().level,
        SupportLevel::NATIVE
    );
    assert!(features
        .effective_support("session.open.reopen")
        .is_none_or(|support| support.level == SupportLevel::UNAVAILABLE));
}

#[test]
fn native_binding_keeps_markup_and_escapes_go_line_separators() {
    let root = TempDir::new().unwrap();
    let adapter = fixture(&root, "idle");
    let session = block_on(adapter.open(request())).unwrap();
    let expected = format!(
        r#"{{"sessionId":"native-session","sessionFile":"{}/a&b<c>\u2028\u2029.jsonl"}}"#,
        root.path().display(),
    );
    assert_eq!(
        session.native_session_id().as_deref(),
        Some(expected.as_str())
    );
    block_on(session.close()).unwrap();
}

#[test]
fn an_event_during_state_refuses_the_read_and_closes_without_a_timeout() {
    let root = TempDir::new().unwrap();
    let adapter = fixture(&root, "unexpected");
    let session = block_on(adapter.open(request())).unwrap();

    let state = block_on(session.state());
    let closed = block_on(session.close());
    assert_eq!(closed, Ok(()));
    assert!(state.is_err(), "{state:?}");
    assert_eq!(commands(&root), ["get_state", "get_state", "eof"]);
}

#[test]
fn state_reports_a_child_crash_as_a_process_failure() {
    let root = TempDir::new().unwrap();
    let adapter = fixture(&root, "crashed");
    let session = block_on(adapter.open(request())).unwrap();

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let error = block_on(session.state()).unwrap_err();
        assert_ne!(error, Error::SessionClosed);
        if error == Error::Harness("exit status 17".into()) {
            break;
        }
        assert!(Instant::now() < deadline, "{error}");
        std::thread::sleep(Duration::from_millis(10));
    }
}
