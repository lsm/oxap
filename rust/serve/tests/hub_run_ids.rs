use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use oxap_protocol::{
    Envelope, EnvelopeType, Message, MessageContent, MessageRole, MessageSubmitRequest,
    RequestedDeliveryMode, SessionOpenRequest,
};
use serde_json::Value;

fn first_run_id(history: Option<&Path>) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_oxap-rust-hub"));
    command.args(["serve", "--stdio"]);
    if let Some(history) = history {
        command.arg("--session-history").arg(history);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut answer = |id: i64| loop {
        let line: Value = serde_json::from_str(&stdout.next().unwrap().unwrap()).unwrap();
        if line["id"] == id {
            return line;
        }
    };
    let open = serde_json::to_string(
        &Envelope::new(
            EnvelopeType::SESSION_OPEN_REQUEST,
            "req",
            &SessionOpenRequest {
                session_id: Some("s".into()),
                ..SessionOpenRequest::default()
            },
        )
        .unwrap(),
    )
    .unwrap();
    writeln!(
        stdin,
        r#"{{"id":1,"op":"open","adapter":"memory","request":{open}}}"#
    )
    .unwrap();
    assert_eq!(answer(1)["ok"], true);
    let mut submit = Envelope::new(
        EnvelopeType::SESSION_MESSAGE_SUBMIT_REQUEST,
        "req",
        &MessageSubmitRequest {
            session_id: "s".into(),
            delivery: RequestedDeliveryMode::AUTO,
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text("x"),
                ..Message::default()
            }],
            ..MessageSubmitRequest::default()
        },
    )
    .unwrap();
    submit.session_id = Some("s".into());
    let submit = serde_json::to_string(&submit).unwrap();
    writeln!(
        stdin,
        r#"{{"id":2,"op":"submit","session_id":"s","request":{submit}}}"#
    )
    .unwrap();
    let run = answer(2)["result"]["run_id"].as_str().unwrap().to_owned();
    drop(stdin);
    child.wait().unwrap();
    run
}

fn tagged(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.len() == 3
        && parts[0] == "run"
        && parts[1].len() == 8
        && parts[1]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && !parts[2].is_empty()
        && parts[2].bytes().all(|byte| byte.is_ascii_digit())
}

#[test]
fn a_hub_with_a_session_history_tags_run_ids_per_start_and_one_without_keeps_them_plain() {
    let directory = std::env::temp_dir().join(format!("oxap-hub-run-ids-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let before = first_run_id(Some(&directory.join("first.jsonl")));
    let after = first_run_id(Some(&directory.join("second.jsonl")));
    let plain = first_run_id(None);
    std::fs::remove_dir_all(&directory).unwrap();
    assert!(
        tagged(&before) && tagged(&after) && before != after,
        "run ids with a history = {before} then {after}, want two different run-<8 hex>-<n> ids"
    );
    assert!(
        plain
            .strip_prefix("run-")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|byte| byte.is_ascii_digit())),
        "run id without a history = {plain}, want run-<n>"
    );
}
