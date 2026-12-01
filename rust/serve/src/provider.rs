use std::io::{BufRead, Write};

use oxap_inference_serve::{
    CreateRequest, Envelope, Runner, CODE_INVALID_REQUEST, CODE_PROTOCOL_VIOLATION, PROFILE,
    PROTOCOL, VERSION,
};
use oxap_provider::{Discoverer, DiscoveryMode, ListingCache};
use oxap_provider_catalog::{Catalog, EnvironmentValue};
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::endpoint::{read_line, EndpointError, DEFAULT_FRAME_LIMIT};

const CREATE: &str = "inference.create.request";

pub fn environment_runner() -> Runner {
    let catalog = Catalog::embedded().clone();
    let environment: Vec<EnvironmentValue> = std::env::vars_os()
        .filter_map(|(name, value)| {
            Some(EnvironmentValue::new(
                name.into_string().ok()?,
                value.into_string().ok()?,
            ))
        })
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
    mut input: impl BufRead,
    mut output: impl Write,
) -> Result<(), EndpointError> {
    loop {
        let line = match read_line(&mut input, DEFAULT_FRAME_LIMIT) {
            Ok(Some(line)) => line,
            Ok(None) => return Ok(()),
            Err(err @ EndpointError::FrameTooLarge(_)) => {
                let refusal = runner
                    .ids
                    .error(None, CODE_INVALID_REQUEST, "stdio line too large");
                write(&mut output, &refusal)?;
                return Err(err);
            }
            Err(err) => return Err(err),
        };
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let mut written = Ok(());
        answer(runner, &line, &mut |envelope| {
            if written.is_ok() {
                written = write(&mut output, &envelope);
            }
        });
        written?;
    }
}

fn write(output: &mut impl Write, envelope: &Envelope) -> std::io::Result<()> {
    writeln!(output, "{}", envelope.to_json())?;
    output.flush()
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

fn answer(runner: &Runner, line: &[u8], emit: &mut dyn FnMut(Envelope)) {
    let Ok(inbound) = serde_json::from_slice::<Inbound>(line) else {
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
        .filter(|_| reply.is_some())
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
