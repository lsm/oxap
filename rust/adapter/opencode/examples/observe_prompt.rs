use std::time::Duration;

use oxap_adapter::runtime::Runtime;
use oxap_adapter_opencode::client::{Client, CreateSessionRequest, Options};
use oxap_adapter_opencode::events::{RunEvents, RunOutput};
use oxap_adapter_opencode::native::{decode_data, observe_run, PromptRequest, TYPE_TEXT_ENDED};
use oxap_protocol::{EnvelopeType, MessageContent, RunCompletedPayload};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint = std::env::args()
        .nth(1)
        .ok_or("loopback endpoint required")?;
    let client = Client::new(&endpoint, Options::default())?;
    let session = client.create_session(&CreateSessionRequest::default())?;
    let mut events = client.subscribe(&session.id, Duration::from_secs(2))?;
    let receipt = client.prompt(
        &session.id,
        &PromptRequest {
            id: "msg_observe".into(),
            delivery: "steer".into(),
            text: "Verify delivery.".into(),
            ..PromptRequest::default()
        },
    )?;

    let mut reducer = RunEvents::new(
        "session-1".into(),
        "run-1".into(),
        receipt.id,
        "fixture/fixture".into(),
        "fixture-revision".into(),
        Runtime::default(),
    );
    let mut output = RunOutput::default();
    let mut starts = 0;
    loop {
        let event = events.next_event()?;
        if event.kind == TYPE_TEXT_ENDED {
            let data: serde_json::Value = decode_data(&event)?;
            let text = data["text"].as_str().ok_or("missing fixture text")?;
            output.content = MessageContent::from_text(text);
        }
        let Some(observation) = observe_run(&event)? else {
            continue;
        };
        let Some(envelope) = reducer.observe(observation, &output)? else {
            continue;
        };
        match &envelope.envelope_type {
            kind if *kind == EnvelopeType::RUN_STARTED && envelope.sequence == Some(1) => {
                starts += 1
            }
            kind if *kind == EnvelopeType::RUN_COMPLETED
                && starts == 1
                && envelope.sequence == Some(2) =>
            {
                let terminal: RunCompletedPayload = envelope.decode_payload()?;
                let text = terminal
                    .final_response
                    .content
                    .text()
                    .ok_or("missing response")?;
                if text.is_empty() {
                    return Err("empty fixture response".into());
                }
                println!(
                    "run starts={starts}, completions=1, final text bytes={}",
                    text.len()
                );
                return Ok(());
            }
            other => return Err(format!("unexpected run event: {other}").into()),
        }
    }
}
