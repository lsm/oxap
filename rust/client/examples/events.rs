use std::process::ExitCode;

use oxap_client::{AgentServiceClient, Error};
use oxap_protocol::{
    Message, MessageContent, MessageRole, MessageSubmitRequest, RequestedDeliveryMode, SessionId,
    SessionOpenRequest,
};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (addr, adapter, session, validate) = match args.as_slice() {
        [addr, adapter, session] => (addr, adapter, session, false),
        [addr, adapter, session, flag] if flag == "validate" => (addr, adapter, session, true),
        _ => {
            eprintln!("usage: events <addr> <adapter> <session-id> [validate]");
            return ExitCode::FAILURE;
        }
    };
    match run(addr, adapter, session, validate) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("events: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(addr: &str, adapter: &str, session: &str, validate: bool) -> Result<(), Error> {
    let mut client = AgentServiceClient::new(addr)?;
    if validate {
        client = client.with_envelope_validation()?;
    }
    let request = SessionOpenRequest {
        session_id: Some(SessionId::new(session)),
        ..SessionOpenRequest::default()
    };
    let session = client.open(adapter, request)?;
    let events = session.events()?;
    let run = session
        .submit(MessageSubmitRequest {
            messages: vec![Message {
                role: MessageRole::USER,
                content: MessageContent::from_text("hello"),
                ..Message::default()
            }],
            delivery: RequestedDeliveryMode::AUTO,
            ..MessageSubmitRequest::default()
        })?
        .run_id
        .ok_or_else(|| Error::Protocol("submit admitted no run".into()))?;
    session.cancel(run.clone())?;
    for envelope in events {
        let envelope = envelope?;
        let scoped = envelope.run_id.as_ref() == Some(&run);
        println!(
            "{}\t{}\t{}",
            envelope.envelope_type,
            if scoped { "run" } else { "session" },
            envelope.sequence.unwrap_or_default()
        );
    }
    println!("end");
    for envelope in session.events_after(run, 1)? {
        let envelope = envelope?;
        println!(
            "{}\tafter\t{}",
            envelope.envelope_type,
            envelope.sequence.unwrap_or_default()
        );
    }
    Ok(())
}
