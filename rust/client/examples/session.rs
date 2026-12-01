use std::process::ExitCode;

use oxap_client::{AgentServiceClient, Error};
use oxap_protocol::{
    Message, MessageContent, MessageRole, MessageSubmitRequest, RequestedDeliveryMode, RunId,
    SessionId, SessionOpenRequest,
};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (addr, adapter, session, validate) = match args.as_slice() {
        [addr, adapter, session] => (addr, adapter, session, false),
        [addr, adapter, session, flag] if flag == "validate" => (addr, adapter, session, true),
        _ => {
            eprintln!("usage: session <addr> <adapter> <session-id> [validate]");
            return ExitCode::FAILURE;
        }
    };
    match run(addr, adapter, session, validate) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("session: {err}");
            ExitCode::FAILURE
        }
    }
}

fn refused(name: &str, result: Result<impl std::fmt::Debug, Error>) -> Result<(), Error> {
    match result {
        Err(Error::Server(server)) => {
            println!("{name}\t{}\t{}", server.status, server.code);
            Ok(())
        }
        Err(err) => Err(err),
        Ok(value) => Err(Error::Protocol(format!(
            "{name} was not refused: {value:?}"
        ))),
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
    let admission = session.submit(MessageSubmitRequest {
        messages: vec![Message {
            role: MessageRole::USER,
            content: MessageContent::from_text("hello"),
            ..Message::default()
        }],
        delivery: RequestedDeliveryMode::AUTO,
        ..MessageSubmitRequest::default()
    })?;
    println!(
        "submitted\t{}\t{}\t{}\t{}",
        admission.session_id,
        admission.accepted,
        admission.admission,
        admission.run_id.is_some()
    );
    let state = session.state()?;
    println!("state\t{}", state.session_id);
    refused("cancel-unknown", session.cancel(RunId::new("r-missing")))?;
    let run = admission.run_id.unwrap_or_default();
    let ack = session.cancel(run.clone())?;
    println!("cancelled\t{}\t{}", ack.accepted, ack.run_id == run);
    let session = client.open(
        adapter,
        SessionOpenRequest {
            session_id: Some(SessionId::new(format!("{}-idle", session.id()))),
            ..SessionOpenRequest::default()
        },
    )?;
    session.close()?;
    println!("closed");
    refused("state-closed", session.state())?;
    refused("close-closed", session.close())
}
