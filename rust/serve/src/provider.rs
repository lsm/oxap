use std::io::{BufRead, Write};

use oxap_inference_serve::{
    CreateRequest, Envelope, Runner, CODE_INVALID_REQUEST, CODE_PROTOCOL_VIOLATION, PROFILE,
    PROTOCOL, VERSION,
};
use oxap_provider::{Discoverer, DiscoveryMode, ListingCache};
use oxap_provider_catalog::{Catalog, EnvironmentValue};
use serde::Deserialize;
use serde_json::value::RawValue;

const CREATE: &str = "inference.create.request";

pub fn environment_runner() -> Runner {
    let catalog = Catalog::embedded().clone();
    let environment: Vec<EnvironmentValue> = std::env::vars()
        .map(|(name, value)| EnvironmentValue::new(name, value))
        .collect();
    let found = Discoverer {
        catalog: &catalog,
        environment: &environment,
        stored: &|_| None,
        cache: ListingCache { dir: None },
    }
    .discover(DiscoveryMode::ForceFetch);
    Runner {
        catalog,
        environment,
        models: found.models,
        key_refused: found.key_refused,
        ..Runner::default()
    }
}

pub fn serve_provider(
    runner: &Runner,
    input: impl BufRead,
    mut output: impl Write,
) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let mut written = Ok(());
        answer(runner, &line, &mut |envelope| {
            if written.is_ok() {
                written = writeln!(output, "{}", envelope.to_json()).and_then(|()| output.flush());
            }
        });
        written?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct Inbound {
    #[serde(default)]
    protocol: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    profile: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    id: String,
    payload: Option<Box<RawValue>>,
}

fn answer(runner: &Runner, line: &str, emit: &mut dyn FnMut(Envelope)) {
    let Ok(inbound) = serde_json::from_str::<Inbound>(line) else {
        return emit(runner.ids.error(
            None,
            CODE_PROTOCOL_VIOLATION,
            "envelope could not be decoded",
        ));
    };
    let reply = Some(inbound.id.as_str()).filter(|id| !id.is_empty());
    let refusal = if inbound.protocol != PROTOCOL || inbound.profile != PROFILE {
        Some((
            CODE_PROTOCOL_VIOLATION,
            format!("this endpoint serves {PROTOCOL} {VERSION} {PROFILE} only"),
        ))
    } else if inbound.version != VERSION {
        Some(("unsupported_version", "unsupported protocol version".into()))
    } else if inbound.kind != CREATE {
        Some((
            CODE_INVALID_REQUEST,
            "this envelope is not accepted by the implementation in its current state".into(),
        ))
    } else {
        None
    };
    if let Some((code, message)) = refusal {
        return emit(runner.ids.error(reply, code, &message));
    }
    let request = inbound
        .payload
        .and_then(|payload| serde_json::from_str::<CreateRequest>(payload.get()).ok());
    let Some(request) = request else {
        return emit(runner.ids.error(
            reply,
            CODE_INVALID_REQUEST,
            "envelope could not be decoded",
        ));
    };
    if let Some(launch) = runner.create(&inbound.id, &request, emit) {
        runner.stream(launch, &|| false, emit);
    }
}
