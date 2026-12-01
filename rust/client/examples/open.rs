use std::process::ExitCode;

use oxap_client::{AgentServiceClient, Error};
use oxap_protocol::{SessionId, SessionOpenRequest};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (addr, adapter, session, missing, validate) = match args.as_slice() {
        [addr, adapter, session, missing] => (addr, adapter, session, missing, false),
        [addr, adapter, session, missing, flag] if flag == "validate" => {
            (addr, adapter, session, missing, true)
        }
        _ => {
            eprintln!("usage: open <addr> <adapter> <session-id> <missing-adapter> [validate]");
            return ExitCode::FAILURE;
        }
    };
    match run(addr, adapter, session, missing, validate) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("open: {err}");
            ExitCode::FAILURE
        }
    }
}

fn named(session: &str) -> SessionOpenRequest {
    SessionOpenRequest {
        session_id: Some(SessionId::new(session)),
        ..SessionOpenRequest::default()
    }
}

fn run(
    addr: &str,
    adapter: &str,
    session: &str,
    missing: &str,
    validate: bool,
) -> Result<(), Error> {
    let mut client = AgentServiceClient::new(addr)?;
    if validate {
        client = client.with_envelope_validation()?;
    }
    let opened = client.open(adapter, named(session))?;
    println!("opened\t{}\t{}", opened.id(), opened.adapter());
    let minted = client.open(adapter, SessionOpenRequest::default())?;
    println!(
        "minted\t{}\t{}",
        !minted.id().as_str().is_empty() && minted.id() != opened.id(),
        minted.adapter()
    );
    for (name, attempt) in [
        ("duplicate", client.open(adapter, named(session))),
        ("unknown", client.open(missing, named(session))),
    ] {
        match attempt {
            Err(Error::Server(server)) => println!("{name}\t{}\t{}", server.status, server.code),
            Err(err) => return Err(err),
            Ok(_) => return Err(Error::Protocol(format!("{name} open was not refused"))),
        }
    }
    Ok(())
}
