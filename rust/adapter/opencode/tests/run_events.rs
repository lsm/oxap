use oxap_adapter::runtime::Runtime;
use oxap_adapter_opencode::events::{RunEvents, RunOutput};
use oxap_adapter_opencode::native::RunObservation;
use oxap_protocol::{
    EnvelopeType, MessageContent, MessageRole, RunCompletedPayload, RunFailedPayload,
    RunStartedPayload, RunStatus,
};

fn run() -> RunEvents {
    RunEvents::new(
        "session-1".into(),
        "run-1".into(),
        "msg_prompt".into(),
        "fixture/model".into(),
        "revision-1".into(),
        Runtime::new(|| 25, |kind| format!("{kind}-1")),
    )
}

fn delivered(inbox_id: &str) -> RunObservation {
    RunObservation::InboxDelivered {
        inbox_id: inbox_id.into(),
    }
}

#[test]
fn matching_delivery_starts_and_completion_preserves_the_output() {
    let mut run = run();
    let output = RunOutput {
        content: MessageContent::from_text("hello"),
        stop_reason: "stop".into(),
        ..RunOutput::default()
    };
    for observation in [
        delivered("msg_other"),
        RunObservation::ExecutionStarted,
        RunObservation::ExecutionSucceeded,
    ] {
        assert!(run.observe(observation, &output).unwrap().is_none());
    }
    let started = run
        .observe(delivered("msg_prompt"), &output)
        .unwrap()
        .unwrap();
    assert_eq!(started.envelope_type, EnvelopeType::RUN_STARTED);
    assert_eq!(started.sequence, Some(1));
    let start: RunStartedPayload = started.decode_payload().unwrap();
    assert_eq!(start.session_id.as_str(), "session-1");
    assert_eq!(start.run_id.as_str(), "run-1");
    assert_eq!(start.status, RunStatus::RUNNING);
    assert_eq!(start.model_id, "fixture/model");
    assert!(run
        .observe(delivered("msg_prompt"), &output)
        .unwrap()
        .is_none());

    let completed = run
        .observe(RunObservation::ExecutionSucceeded, &output)
        .unwrap()
        .unwrap();
    assert_eq!(completed.envelope_type, EnvelopeType::RUN_COMPLETED);
    assert_eq!(completed.sequence, Some(2));
    assert_eq!(completed.capability_revision.as_deref(), Some("revision-1"));
    let terminal: RunCompletedPayload = completed.decode_payload().unwrap();
    assert_eq!(terminal.final_response.role, MessageRole::ASSISTANT);
    assert_eq!(
        terminal.final_response.content.text().as_deref(),
        Some("hello")
    );
    assert_eq!(terminal.stop_reason, "stop");
    assert!(run
        .observe(RunObservation::ExecutionSucceeded, &output)
        .unwrap()
        .is_none());
}

#[test]
fn interruption_after_delivery_and_withdrawal_before_delivery_fail_once() {
    let output = RunOutput::default();
    let mut active = run();
    active
        .observe(delivered("msg_prompt"), &output)
        .unwrap()
        .unwrap();
    let mut pending = run();
    for (reducer, observation, sequence, code) in [
        (
            &mut active,
            RunObservation::ExecutionInterrupted {
                reason: "native stop".into(),
            },
            2,
            "opencode_execution_interrupted",
        ),
        (
            &mut pending,
            RunObservation::InboxCancelled {
                inbox_id: "msg_prompt".into(),
            },
            1,
            "opencode_input_cancelled",
        ),
    ] {
        let failed = reducer.observe(observation, &output).unwrap().unwrap();
        assert_eq!(failed.envelope_type, EnvelopeType::RUN_FAILED);
        assert_eq!(failed.sequence, Some(sequence));
        let failure: RunFailedPayload = failed.decode_payload().unwrap();
        assert_eq!(failure.error.code, code);
        assert!(reducer
            .observe(delivered("msg_prompt"), &output)
            .unwrap()
            .is_none());
    }
}
