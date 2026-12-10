use futures::{executor::block_on, StreamExt};
use oxap_adapter::{runtime::Runtime, Adapter as _, Error, OpenRequest, SubmitRequest};
use oxap_adapter_opencode::adapter::{Adapter, Config};
use oxap_protocol::{
    ActionCallPayload, Admission, ContentDeltaPayload, ContentPartType, EnvelopeType, Message,
    MessageContent, MessageRole, MessageSubmitRequest, Participant, RunCompletedPayload,
    RunFailedPayload, SessionStatus,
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
        if expected_failure.as_deref() == Some("step-failure") {
            assert_eq!(admission.admission, Admission::STARTED);
            assert_eq!(events.len(), 2);
            assert_eq!(events[0].envelope_type, EnvelopeType::RUN_STARTED);
            assert_eq!(events[1].envelope_type, EnvelopeType::RUN_FAILED);
            assert_eq!(events[1].run_id, admission.run_id);
            let failure: RunFailedPayload = events[1].decode_payload().map_err(Error::harness)?;
            println!("{}", serde_json::to_string(&failure)?);
            session.close().await?;
            return Ok(());
        }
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
        assert_eq!(events.len(), 9);
        assert_eq!(events[0].envelope_type, EnvelopeType::RUN_STARTED);
        assert_eq!(events[8].envelope_type, EnvelopeType::RUN_COMPLETED);
        assert_eq!(events[8].run_id, admission.run_id);
        let terminal: RunCompletedPayload = events[8].decode_payload().map_err(Error::harness)?;
        let parts = terminal
            .final_response
            .content
            .parts()
            .ok_or("missing fixture parts")?;
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].part_type, ContentPartType::REASONING);
        assert_eq!(parts[1].part_type, ContentPartType::TEXT);
        let mut reasoning = String::new();
        let mut text = String::new();
        for event in &events[1..5] {
            assert_eq!(event.envelope_type, EnvelopeType::CONTENT_DELTA);
            let delta: ContentDeltaPayload = event.decode_payload().map_err(Error::harness)?;
            assert_eq!(delta.message_id, terminal.final_response.id);
            reasoning.push_str(&delta.part.reasoning);
            text.push_str(&delta.part.text);
        }
        let actions = &events[5..8];
        for (event, kind) in actions.iter().zip([
            EnvelopeType::ACTION_CALL_REQUESTED,
            EnvelopeType::ACTION_CALL_STARTED,
            EnvelopeType::ACTION_CALL_COMPLETED,
        ]) {
            assert_eq!(event.envelope_type, kind);
            assert_eq!(event.tool_call_id, actions[0].tool_call_id);
        }
        assert_eq!(actions[1].in_reply_to.as_ref(), Some(&actions[0].id));
        assert_eq!(actions[2].in_reply_to.as_ref(), Some(&actions[1].id));
        let tool: ActionCallPayload = actions[2].decode_payload().map_err(Error::harness)?;
        assert_eq!(tool.name, "read");
        assert!(tool.result.is_some());
        assert_eq!(reasoning, parts[0].reasoning);
        assert_eq!(text, parts[1].text);
        assert_eq!(terminal.stop_reason, "stop");
        let usage = terminal.usage.ok_or("missing native step usage")?;
        assert_eq!(usage.input_tokens, Some(1));
        assert_eq!(usage.output_tokens, Some(1));
        assert_eq!(usage.total_tokens, Some(2));
        assert_eq!(session.state().await?.status, SessionStatus::IDLE);
        session.close().await?;
        println!(
            "accepted prompts=1, deltas=4, tool actions=3, reasoning bytes={}, final text bytes={}, stop=stop, total tokens=2, state=idle",
            reasoning.len(), text.len()
        );
        Ok(())
    })
}
