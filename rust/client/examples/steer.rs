use std::process::ExitCode;

use oxap_client::{AgentServiceClient, Error};
use oxap_protocol::{
    EnvelopeType, Message, MessageContent, MessageRole, MessageSubmitRequest,
    RequestedDeliveryMode, SessionId, SessionOpenRequest,
};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [addr, adapter, session] = args.as_slice() else {
        eprintln!("usage: steer <addr> <adapter> <session-id>");
        return ExitCode::FAILURE;
    };
    match run(addr, adapter, session) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("steer: {err}");
            ExitCode::FAILURE
        }
    }
}

fn submit(text: &str, delivery: RequestedDeliveryMode) -> MessageSubmitRequest {
    MessageSubmitRequest {
        messages: vec![Message {
            role: MessageRole::USER,
            content: MessageContent::from_text(text),
            ..Message::default()
        }],
        delivery,
        ..MessageSubmitRequest::default()
    }
}

fn run(addr: &str, adapter: &str, session: &str) -> Result<(), Error> {
    let request = SessionOpenRequest {
        session_id: Some(SessionId::new(session)),
        ..SessionOpenRequest::default()
    };
    let session = AgentServiceClient::new(addr)?.open(adapter, request)?;
    let events = session.events()?;
    let run = session
        .submit(submit("hello", RequestedDeliveryMode::AUTO))?
        .run_id
        .ok_or_else(|| Error::Protocol("submit admitted no run".into()))?;
    let steered = session.submit(submit("also", RequestedDeliveryMode::STEER))?;
    println!("admitted\t{}", steered.admission);
    session.cancel(run.clone())?;
    for envelope in events {
        let envelope = envelope?;
        let settles = [
            EnvelopeType::RUN_STEER_APPLIED,
            EnvelopeType::RUN_STEER_DROPPED,
        ];
        let named = if settles.contains(&envelope.envelope_type) {
            let payload: serde_json::Value = envelope
                .payload
                .as_ref()
                .and_then(|raw| serde_json::from_str(raw.get()).ok())
                .unwrap_or_default();
            let ours = payload["submission_id"] == steered.submission_id.as_str();
            if ours {
                "steer"
            } else {
                "other"
            }
        } else {
            "-"
        };
        println!(
            "{}\t{}\t{}",
            envelope.envelope_type,
            named,
            envelope.sequence.unwrap_or_default()
        );
    }
    println!("end");
    Ok(())
}
