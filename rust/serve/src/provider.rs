use std::io::{BufRead, Write};
use std::sync::{Mutex, PoisonError};

use oxap_inference_serve::{
    CreateRequest, Envelope, Launch, Runner, CODE_INVALID_REQUEST, CODE_PROTOCOL_VIOLATION,
    PROFILE, PROTOCOL, VERSION,
};
use oxap_provider::{Discoverer, DiscoveryMode, ListingCache};
use oxap_provider_catalog::{Catalog, EnvironmentValue};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::Value;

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
    output: impl Write + Send,
) -> Result<(), EndpointError> {
    let sink = Mutex::new((output, Ok(())));
    let emit = |envelope: Envelope| {
        let mut sink = sink.lock().unwrap_or_else(PoisonError::into_inner);
        if sink.1.is_ok() {
            sink.1 = write(&mut sink.0, &envelope);
        }
    };
    let emit = &emit;
    std::thread::scope(|scope| -> Result<(), EndpointError> {
        loop {
            let Some(line) = read_line(&mut input, DEFAULT_FRAME_LIMIT)? else {
                return Ok(());
            };
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            if let Some(launch) = answer(runner, &line, &mut |envelope| emit(envelope))? {
                scope.spawn(move || {
                    runner.stream(launch, &|| false, &mut |envelope| emit(envelope))
                });
            }
            let broken = &mut sink.lock().unwrap_or_else(PoisonError::into_inner).1;
            std::mem::replace(broken, Ok(()))?;
        }
    })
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
    payload: Option<Box<RawValue>>,
}

fn answer(
    runner: &Runner,
    line: &[u8],
    emit: &mut dyn FnMut(Envelope),
) -> Result<Option<Launch>, EndpointError> {
    let malformed = |detail: &str| EndpointError::MalformedLine(detail.into());
    let shape: Value = serde_json::from_slice(line)
        .map_err(|err| EndpointError::MalformedLine(err.to_string()))?;
    let Some(object) = shape.as_object() else {
        return Err(malformed("the line is not a JSON object"));
    };
    if !object.contains_key("protocol") {
        return Err(malformed("the line declares no protocol"));
    }
    let id = object.get("id").and_then(Value::as_str).unwrap_or_default();
    if id.is_empty() {
        return Err(malformed("the envelope names no id to answer"));
    }
    let Ok(inbound) = serde_json::from_slice::<Inbound>(line) else {
        emit(runner.ids.error(
            Some(id),
            CODE_INVALID_REQUEST,
            "envelope could not be decoded",
        ));
        return Ok(None);
    };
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
        emit(runner.ids.error(Some(id), code, &message));
        return Ok(None);
    }
    let request = inbound
        .payload
        .and_then(|payload| serde_json::from_str::<CreateRequest>(payload.get()).ok());
    let Some(request) = request else {
        emit(runner.ids.error(
            Some(id),
            CODE_INVALID_REQUEST,
            "envelope could not be decoded",
        ));
        return Ok(None);
    };
    Ok(runner.create(id, &request, emit))
}
