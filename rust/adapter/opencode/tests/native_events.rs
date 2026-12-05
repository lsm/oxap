use std::path::Path;

use oxap_adapter_opencode::native::{
    decode_data, decode_event, durable, session_scoped, supported, valid_event_id,
    valid_session_id, Error, Event,
};
use serde_json::Value;

const STARTED: &str = r#"{"id":"evt_1","type":"session.execution.started","durable":{"aggregateID":"ses_1","seq":1,"version":1},"data":{"sessionID":"ses_1"}}"#;

fn corpus_frames() -> Vec<String> {
    let catalog: Value =
        serde_json::from_str(include_str!("../../../../harnesses/opencode.json")).unwrap();
    let versions = catalog["versions"].as_array().unwrap();
    let mut current = versions
        .iter()
        .filter(|version| version["status"] == "current");
    let corpus = current.next().unwrap()["corpus"].as_str().unwrap();
    assert!(current.next().is_none());
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(corpus);
    let mut frames = Vec::new();
    for case in std::fs::read_dir(root).unwrap() {
        let Ok(native) = std::fs::read_to_string(case.unwrap().path().join("native.jsonl")) else {
            continue;
        };
        for line in native.lines().filter(|line| !line.trim().is_empty()) {
            let item: Value = serde_json::from_str(line).unwrap();
            if let Some(raw) = item.get("raw") {
                frames.push(raw.to_string());
            }
        }
    }
    frames
}

fn holds_go_s_invariants(event: &Event) {
    assert!(valid_event_id(&event.id), "{}", event.id);
    if !event.data.is_empty() {
        serde_json::from_str::<Value>(&event.data).unwrap();
    }
    if !session_scoped(&event.kind) {
        return;
    }
    assert!(supported(&event.kind) && valid_session_id(&event.session_id));
    assert_eq!(
        durable(&event.kind),
        event.durable.is_some(),
        "{}",
        event.kind
    );
    if let Some(position) = &event.durable {
        assert_eq!(position.aggregate_id, event.session_id);
        assert!(position.seq >= 0);
    }
}

#[test]
fn every_corpus_event_decodes_with_its_session_and_the_durability_its_type_declares() {
    let frames = corpus_frames();
    assert!(frames.len() > 20, "{} frames", frames.len());
    for frame in frames {
        let event = decode_event(&frame).unwrap_or_else(|error| panic!("{frame}: {error}"));
        holds_go_s_invariants(&event);
    }
}

#[test]
fn decode_event_refuses_a_key_written_twice_at_any_depth_and_admits_the_same_event_without_it() {
    for raw in [
        r#"{"id":"evt_1","type":"session.execution.started","type":"session.renamed","durable":{"aggregateID":"ses_1","seq":1,"version":1},"data":{"sessionID":"ses_1"}}"#,
        r#"{"id":"evt_1","type":"session.execution.started","durable":{"aggregateID":"ses_1","seq":1,"version":1},"data":{"sessionID":"ses_1","a":1,"a":2}}"#,
        r#"{"id":"evt_1","type":"session.execution.started","durable":{"aggregateID":"ses_1","seq":1,"seq":2,"version":1},"data":{"sessionID":"ses_1"}}"#,
    ] {
        let refused = decode_event(raw).unwrap_err().to_string();
        assert!(refused.contains("duplicate object key"), "{refused}");
    }
    let event = decode_event(STARTED).unwrap();
    assert!(valid_event_id(&event.id));
    holds_go_s_invariants(&event);
}

#[test]
fn a_session_event_needs_its_session_a_known_type_and_its_durability() {
    let refusals = [
        (
            r#"{"id":"bad","type":"server.connected"}"#,
            "invalid event id",
        ),
        (
            r#"{"id":"evt_1","type":"session.execution.started","durable":{"aggregateID":"ses_1","seq":1,"version":1},"data":{}}"#,
            "session.execution.started without a session id",
        ),
        (
            r#"{"id":"evt_1","type":"session.execution.started","data":{"sessionID":"ses_1"}}"#,
            "session.execution.started without its durable position",
        ),
        (
            r#"{"id":"evt_1","type":"session.execution.started","durable":{"aggregateID":"ses_2","seq":1,"version":1},"data":{"sessionID":"ses_1"}}"#,
            "session.execution.started without its durable position",
        ),
        (
            r#"{"id":"evt_2","type":"session.text.delta","durable":{"aggregateID":"ses_1","seq":1,"version":1},"data":{"sessionID":"ses_1"}}"#,
            "ephemeral session.text.delta with a durable position",
        ),
        (
            r#"{"id":"evt_1","type":"session.execution.started","extra":1}"#,
            "envelope",
        ),
    ];
    for (raw, detail) in refusals {
        let refused = decode_event(raw).unwrap_err().to_string();
        assert!(refused.contains(detail), "{raw}: {refused}");
    }
    assert_eq!(
        decode_event(r#"{"id":"evt_3","type":"session.future","data":{"sessionID":"ses_1"}}"#)
            .unwrap_err(),
        Error::UnsupportedType("session.future".into())
    );
    let unscoped = decode_event(r#"{"id":"evt_4","type":"server.heartbeat"}"#).unwrap();
    assert_eq!(
        (unscoped.session_id.as_str(), unscoped.data.as_str()),
        ("", "")
    );
}

#[test]
fn event_data_decodes_strictly_and_names_its_type_when_it_does_not() {
    #[derive(Debug, Default, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Scoped {
        #[serde(rename = "sessionID")]
        session_id: String,
    }
    let event = decode_event(STARTED).unwrap();
    assert_eq!(decode_data::<Scoped>(&event).unwrap().session_id, "ses_1");
    let mut extra = event.clone();
    extra.data = r#"{"sessionID":"ses_1","other":1}"#.into();
    assert!(decode_data::<Scoped>(&extra)
        .unwrap_err()
        .to_string()
        .starts_with("opencode native: invalid wire payload: session.execution.started data: "));
}

#[test]
fn a_lone_surrogate_escape_decodes_as_the_replacement_character_as_go_s_decoder_reads_it() {
    let event = decode_event(
        r#"{"id":"evt_5","type":"session.text.delta","data":{"sessionID":"ses_1","delta":"\ud800"}}"#,
    )
    .unwrap();
    assert_eq!(event.session_id, "ses_1");
    let data: serde_json::Map<String, Value> = decode_data(&event).unwrap();
    assert_eq!(data["delta"], "\u{fffd}");
}

#[test]
fn an_event_without_data_fails_its_data_decode_with_go_s_eof() {
    let bare = decode_event(r#"{"id":"evt_6","type":"server.heartbeat"}"#).unwrap();
    assert_eq!(
        decode_data::<Option<Value>>(&bare).unwrap_err().to_string(),
        "opencode native: invalid wire payload: server.heartbeat data: EOF"
    );
}

#[test]
fn archive_events_are_durable() {
    for kind in ["session.archived", "session.unarchived"] {
        let raw = format!(
            r#"{{"id":"evt_1","type":"{kind}","data":{{"sessionID":"ses_1"}},"durable":{{"aggregateID":"ses_1","seq":1,"version":1}}}}"#
        );
        let event = decode_event(&raw).unwrap();
        assert!(durable(&event.kind));
    }
}

#[test]
fn first_token_event_is_durable() {
    let event = decode_event(
        r#"{"id":"evt_1","type":"session.step.first-token","data":{"sessionID":"ses_a","assistantMessageID":"msg_a"},"durable":{"aggregateID":"ses_a","seq":1,"version":1}}"#,
    )
    .unwrap();
    holds_go_s_invariants(&event);
}

#[test]
fn run_observations_read_inbox_identity_and_execution_outcome() {
    use oxap_adapter_opencode::native::{observe_run, RunObservation};

    let mut delivered = 0;
    let mut succeeded = 0;
    let mut failed = 0;
    for frame in corpus_frames() {
        let event = decode_event(&frame).unwrap();
        match observe_run(&event).unwrap() {
            Some(RunObservation::InboxDelivered { inbox_id }) => {
                assert!(inbox_id.starts_with("msg_"));
                assert_eq!(
                    inbox_id,
                    serde_json::from_str::<Value>(&event.data).unwrap()["inboxID"]
                );
                delivered += 1;
            }
            Some(RunObservation::ExecutionSucceeded) => succeeded += 1,
            Some(RunObservation::ExecutionFailed(error)) => {
                assert_eq!(
                    error.message,
                    serde_json::from_str::<Value>(&event.data).unwrap()["error"]["message"]
                );
                failed += 1;
            }
            _ => {}
        }
    }
    assert!(delivered > 0 && succeeded > 0 && failed > 0);
}

#[test]
fn run_observations_keep_interrupts_distinct_and_refuse_malformed_settlement() {
    use oxap_adapter_opencode::native::{observe_run, RunObservation};

    let event = |kind: &str, data: &str| {
        decode_event(&format!(
            r#"{{"id":"evt_8","type":"{kind}","durable":{{"aggregateID":"ses_1","seq":8,"version":1}},"data":{data}}}"#
        ))
        .unwrap()
    };
    let interrupted = event(
        "session.execution.interrupted",
        r#"{"sessionID":"ses_1","reason":"abort"}"#,
    );
    assert_eq!(
        observe_run(&interrupted).unwrap(),
        Some(RunObservation::ExecutionInterrupted {
            reason: "abort".into()
        })
    );
    let cancelled = event(
        "session.inbox.cancelled",
        r#"{"sessionID":"ses_1","inboxID":"msg_pending"}"#,
    );
    assert_eq!(
        observe_run(&cancelled).unwrap(),
        Some(RunObservation::InboxCancelled {
            inbox_id: "msg_pending".into()
        })
    );
    let enqueued = event(
        "session.inbox.enqueued",
        r#"{"sessionID":"ses_1","inboxID":"msg_child","item":{"type":"subagent","delivery":"queue","payload":{}}}"#,
    );
    assert_eq!(
        observe_run(&enqueued).unwrap(),
        Some(RunObservation::InboxEnqueued {
            inbox_id: "msg_child".into(),
            item_type: "subagent".into()
        })
    );
    let malformed = event(
        "session.execution.failed",
        r#"{"sessionID":"ses_1","error":{"message":42}}"#,
    );
    assert!(
        matches!(observe_run(&malformed), Err(Error::InvalidWire(message)) if message.starts_with("session.execution.failed data:"))
    );
    assert_eq!(
        observe_run(&decode_event(r#"{"id":"evt_1","type":"server.connected"}"#).unwrap()).unwrap(),
        None
    );
}
