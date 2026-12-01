use std::process::ExitCode;

use oxap_client::{AgentServiceClient, Error};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [addr, adapter, missing] = args.as_slice() else {
        eprintln!("usage: discover <addr> <adapter> <missing-adapter>");
        return ExitCode::FAILURE;
    };
    match run(addr, adapter, missing) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("discover: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(addr: &str, adapter: &str, missing: &str) -> Result<(), Error> {
    let client = AgentServiceClient::new(addr)?;
    for info in client.adapters()? {
        println!(
            "adapter\t{}\t{}\t{}",
            info.name, info.capability_revision, info.error
        );
    }
    let capabilities = client.capabilities(adapter)?;
    println!(
        "capabilities\t{}\t{}",
        capabilities.revision, capabilities.descriptor.endpoint.id
    );
    match client.capabilities(missing) {
        Err(Error::Server(server)) => {
            println!("refused\t{}\t{}", server.status, server.code);
            Ok(())
        }
        Err(err) => Err(err),
        Ok(_) => Err(Error::Protocol(format!("{missing} was not refused"))),
    }
}
