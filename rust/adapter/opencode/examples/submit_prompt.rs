use futures::{executor::block_on, StreamExt};
use oxap_adapter::{runtime::Runtime, Adapter as _, Error, OpenRequest, SubmitRequest};
use oxap_adapter_opencode::adapter::{Adapter, Config};
use oxap_protocol::{
    Admission, EnvelopeType, Message, MessageContent, MessageRole, MessageSubmitRequest,
    Participant, RunCompletedPayload, RunFailedPayload, SessionStatus,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = std::env::args()
        .nth(1)
        .ok_or("loopback endpoint required")?;
    let expected_failure = std::env::args().nth(2);
    block_on(async move {
        let adapter = Adapter::new(Config {
            endpoint,
            ..Config::default()
        })?
        .with_runtime(Runtime::default());
        let session = adapter
            .open(OpenRequest {
                session_id: "verify-session".into(),
                participant: Participant {
                    id: "verify-user".into(),
                    ..Participant::default()
                },
                ..OpenRequest::default()
            })
            .await?;
        let submit = || SubmitRequest {
            request: MessageSubmitRequest {
                session_id: "verify-session".into(),
                messages: vec![Message {
                    role: MessageRole::USER,
                    content: MessageContent::from_text("Verify delivery."),
                    ..Message::default()
                }],
                ..MessageSubmitRequest::default()
            },
            ..SubmitRequest::default()
        };
        let (admission, mut stream) = session.submit(submit()).await?;
        if expected_failure.as_deref() == Some("queue") {
            assert_eq!(admission.admission, Admission::STARTED);
            let start = stream.next().await.ok_or("missing first start")??;
            assert_eq!(start.envelope_type, EnvelopeType::RUN_STARTED);
            let (queued, mut queued_events) = session.submit(submit()).await?;
            assert_eq!(queued.admission, Admission::QUEUED);
            assert_eq!(queued.delivery_resolution, "session_busy");
            let terminal = stream.next().await.ok_or("missing first completion")??;
            assert_eq!(terminal.envelope_type, EnvelopeType::RUN_COMPLETED);
            assert_eq!(terminal.run_id, admission.run_id);
            let promoted = queued_events.next().await.ok_or("missing queued start")??;
            assert_eq!(promoted.envelope_type, EnvelopeType::RUN_STARTED);
            assert_eq!(promoted.sequence, Some(1));
            let completed = queued_events
                .next()
                .await
                .ok_or("missing queued completion")??;
            assert_eq!(completed.envelope_type, EnvelopeType::RUN_COMPLETED);
            assert_eq!(completed.run_id, queued.run_id);
            assert!(queued_events.next().await.is_none());
            assert_eq!(session.state().await?.status, SessionStatus::IDLE);
            session.close().await?;
            println!(
                "started admissions=1, queued admissions=1, starts=2, completions=2, state=idle"
            );
            return Ok(());
        }
        let events = stream
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(expected) = expected_failure {
            assert_eq!(admission.admission, Admission::QUEUED);
            assert!(admission.accepted && admission.message_ids.is_empty());
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].envelope_type, EnvelopeType::RUN_FAILED);
            assert_eq!(events[0].run_id, admission.run_id);
            assert_eq!(events[0].sequence, Some(1));
            let failure: RunFailedPayload = events[0].decode_payload().map_err(Error::harness)?;
            assert_eq!(failure.error.code, expected);
            assert_eq!(session.state().await.unwrap_err(), Error::SessionClosed);
            println!(
                "queued admissions=1, run failures=1, code={}, session=closed",
                failure.error.code
            );
            return Ok(());
        }
        assert_eq!(admission.admission, Admission::STARTED);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].envelope_type, EnvelopeType::RUN_STARTED);
        assert_eq!(events[1].envelope_type, EnvelopeType::RUN_COMPLETED);
        assert_eq!(events[1].run_id, admission.run_id);
        let terminal: RunCompletedPayload = events[1].decode_payload().map_err(Error::harness)?;
        let text = terminal
            .final_response
            .content
            .text()
            .filter(|text| !text.is_empty())
            .expect("the fixture returns text");
        assert_eq!(terminal.stop_reason, "stop");
        assert_eq!(session.state().await?.status, SessionStatus::IDLE);
        session.close().await?;
        println!(
            "accepted prompts=1, run events=2, final text bytes={}, stop=stop, state=idle",
            text.len()
        );
        Ok(())
    })
}
