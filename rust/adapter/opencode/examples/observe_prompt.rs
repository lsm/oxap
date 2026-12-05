use std::time::Duration;

use oxap_adapter_opencode::client::{Client, CreateSessionRequest, Options};
use oxap_adapter_opencode::native::{observe_run, PromptRequest, RunObservation};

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

    let mut delivered = 0;
    loop {
        match observe_run(&events.next_event()?)? {
            Some(RunObservation::InboxDelivered { inbox_id }) if inbox_id == receipt.id => {
                delivered += 1;
            }
            Some(RunObservation::ExecutionSucceeded) if delivered == 1 => {
                println!("inbox deliveries={delivered}, successful executions=1");
                return Ok(());
            }
            Some(outcome) => return Err(format!("unexpected observation: {outcome:?}").into()),
            None => {}
        }
    }
}
