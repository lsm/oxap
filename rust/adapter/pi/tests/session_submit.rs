#![cfg(unix)]

use futures::{executor::block_on, StreamExt};
use oxap_adapter::{Adapter, Error, OpenRequest, SubmitRequest};
use oxap_adapter_pi::adapter::{Adapter as PiAdapter, Config};
use oxap_protocol::{
    EnvelopeType, Message, MessageContent, MessageRole, Participant, SessionStatus,
};
use tempfile::TempDir;

const PI: &str = r#"set -eu
number=0
while IFS= read -r line; do
    number=$((number + 1))
    printf '%s\n' "$line" >> rpc.log
    case $line in
        *'"type":"get_state"'*)
            printf '{"type":"response","id":"req_%s","command":"get_state","success":true,"data":{"sessionId":"native","thinkingLevel":"off","steeringMode":"all","followUpMode":"all"}}\n' "$number"
            ;;
        *'"type":"prompt"'*)
            printf '%s\n' '{"type":"agent_start"}'
            printf '{"type":"response","id":"req_%s","command":"prompt","success":true}\n' "$number"
            case $MODE in
                complete)
                    printf '%s\n' '{"type":"agent_end","messages":[{"role":"assistant","api":"a","provider":"p","model":"m","timestamp":1,"usage":{},"stopReason":"stop","content":"from Pi"}],"willRetry":false}' '{"type":"agent_settled"}'
                    ;;
                active) ;;
                *) exit 3 ;;
            esac
            ;;
        *) exit 4 ;;
    esac
done
"#;

fn adapter(root: &TempDir, mode: &str) -> PiAdapter {
    PiAdapter::new(Config {
        executable: "/bin/sh".into(),
        args: vec!["-c".into(), PI.into()],
        working_directory: root.path().to_str().unwrap().into(),
        environment: Some(vec![format!("MODE={mode}")]),
        ..Config::default()
    })
    .unwrap()
}

fn open_request() -> OpenRequest {
    OpenRequest {
        session_id: "session".into(),
        participant: Participant {
            id: "user".into(),
            ..Participant::default()
        },
        ..OpenRequest::default()
    }
}

fn prompt(text: &str) -> SubmitRequest {
    SubmitRequest {
        request: oxap_protocol::MessageSubmitRequest {
            session_id: "session".into(),
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text(text),
                ..Message::default()
            }],
            ..Default::default()
        },
        ..SubmitRequest::default()
    }
}

#[test]
fn submit_waits_for_start_and_streams_one_numbered_terminal() {
    let root = TempDir::new().unwrap();
    let adapter = adapter(&root, "complete");
    let session = block_on(adapter.open(open_request())).unwrap();
    let (first, second) = block_on(async {
        let mut ids = Vec::new();
        for prompt in [prompt("first"), prompt("second")] {
            let (admitted, stream) = session.submit(prompt).await.unwrap();
            assert!(admitted.accepted);
            assert_eq!(admitted.admission.as_str(), "started");
            assert_eq!(admitted.effective_delivery.as_str(), "start");
            assert_eq!(admitted.message_ids.len(), 1);
            let events: Vec<_> = stream.map(Result::unwrap).collect().await;
            assert_eq!(events.len(), 2);
            assert_eq!(events[0].envelope_type, EnvelopeType::RUN_STARTED);
            assert_eq!(events[1].envelope_type, EnvelopeType::RUN_COMPLETED);
            assert_eq!(events[0].sequence, Some(1));
            assert_eq!(events[1].sequence, Some(2));
            assert!(events.iter().all(|event| event.run_id == admitted.run_id));
            let result: oxap_protocol::RunCompletedPayload = events[1].decode_payload().unwrap();
            assert_eq!(
                result.final_response.content.text().as_deref(),
                Some("from Pi")
            );
            ids.push(admitted.run_id.unwrap());
        }
        session.close().await.unwrap();
        (ids.remove(0), ids.remove(0))
    });
    assert_ne!(first, second);
    let native = std::fs::read_to_string(root.path().join("rpc.log")).unwrap();
    assert!(native.contains(r#""message":"first""#));
    assert!(native.contains(r#""message":"second""#));
    println!("native prompts=2 started=2 completed=2 terminal_sequences=2,2");
}

#[test]
fn an_active_run_rejects_a_second_prompt_and_close_settles_the_stream() {
    let root = TempDir::new().unwrap();
    let adapter = adapter(&root, "active");
    let session = block_on(adapter.open(open_request())).unwrap();
    block_on(async {
        assert!(matches!(
            session.submit(prompt("/reset")).await,
            Err(Error::UnsupportedInput)
        ));
        let (admitted, mut stream) = session.submit(prompt("first")).await.unwrap();
        let state = session.state().await.unwrap();
        assert_eq!(state.status, SessionStatus::RUNNING);
        assert_eq!(state.active_run_id, admitted.run_id);
        assert!(matches!(
            session.submit(prompt("second")).await,
            Err(Error::RunActive)
        ));
        session.close().await.unwrap();
        assert_eq!(
            stream.next().await.unwrap().unwrap().envelope_type,
            EnvelopeType::RUN_STARTED
        );
        let failure = stream.next().await.unwrap().unwrap();
        assert_eq!(failure.envelope_type, EnvelopeType::RUN_FAILED);
        assert_eq!(failure.sequence, Some(2));
        assert!(stream.next().await.is_none());
    });
    let native = std::fs::read_to_string(root.path().join("rpc.log")).unwrap();
    assert_eq!(native.matches(r#""type":"prompt""#).count(), 1);
    println!("active run: prompts=1 started=1 failed=1 end_sequence=2");
}
