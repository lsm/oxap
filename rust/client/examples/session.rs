use std::process::ExitCode;

use oxap_client::{final_text, AgentServiceClient, Error, Session};
use oxap_protocol::{
    EnvelopeId, InputAnswer, InteractionId, Message, MessageContent, MessageRole,
    MessageSubmitRequest, ParticipantId, PermissionResolveRequest, RequestedDeliveryMode, RunId,
    SessionId, SessionOpenRequest, UserInputResolveRequest,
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
    let http = reqwest::blocking::Client::builder()
        .no_proxy()
        .build()
        .map_err(|err| Error::Transport(err.to_string()))?;
    let mut client = AgentServiceClient::new(addr)?.with_http_client(http);
    if validate {
        client = client.with_envelope_validation()?;
    }
    let request = SessionOpenRequest {
        session_id: Some(SessionId::new(session)),
        ..SessionOpenRequest::default()
    };
    let session = client.open(adapter, request)?;
    let admission = session.submit(hello())?;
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
    let gated = client.open(
        adapter,
        SessionOpenRequest {
            session_id: Some(SessionId::new(format!("{}-gates", session.id()))),
            ..SessionOpenRequest::default()
        },
    )?;
    gates(&gated)?;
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

fn hello() -> MessageSubmitRequest {
    MessageSubmitRequest {
        messages: vec![Message {
            role: MessageRole::USER,
            content: MessageContent::from_text("hello"),
            ..Message::default()
        }],
        delivery: RequestedDeliveryMode::AUTO,
        ..MessageSubmitRequest::default()
    }
}

fn pending(session: &Session) -> Result<InteractionId, Error> {
    let state = session.state()?;
    state
        .active_runs
        .first()
        .and_then(|run| run.pending_interactions.first().cloned())
        .ok_or_else(|| Error::Protocol(format!("no pending interaction in {state:?}")))
}

fn gates(session: &Session) -> Result<(), Error> {
    let tools = session.tools(&[])?;
    println!(
        "tools\t{}\t{}",
        tools.tools.session_id.as_ref() == Some(session.id()),
        !tools.revision.is_empty()
    );
    let models = session.models(&[])?;
    println!(
        "models\t{}\t{}",
        &models.models.session_id == session.id(),
        models.revision == tools.revision
    );
    let events = session.events()?;
    let run = session
        .submit_with_envelope_id(hello(), EnvelopeId::new("req-gates"))?
        .run_id
        .unwrap_or_default();
    let permission = pending(session)?;
    session.resolve_permission(PermissionResolveRequest {
        interaction_id: permission.clone(),
        requested_by: ParticipantId::new("reference.memory"),
        run_id: run.clone(),
        choice_id: "approve".into(),
        granted: true,
        ..PermissionResolveRequest::default()
    })?;
    let input = pending(session)?;
    println!("permission-resolved\t{}", input != permission);
    session.resolve_input(UserInputResolveRequest {
        interaction_id: input,
        requested_by: ParticipantId::new("reference.memory"),
        run_id: run,
        answers: vec![InputAnswer {
            question_id: "choice".into(),
            selected_option_ids: vec!["yes".into()],
            ..InputAnswer::default()
        }],
        ..UserInputResolveRequest::default()
    })?;
    println!("input-resolved");
    for envelope in events {
        if let Some(text) = final_text(&envelope?) {
            println!("final\t{text}");
        }
    }
    Ok(())
}
