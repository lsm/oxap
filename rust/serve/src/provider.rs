use std::io::{BufRead, Write};
use std::sync::{mpsc, Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use oxap_inference_serve::{
    CreateRequest, Launch, Runner, CODE_INVALID_REQUEST, CODE_PROTOCOL_VIOLATION, PROFILE,
    PROTOCOL, VERSION,
};
use oxap_provider::{Discoverer, DiscoveryMode, ListingCache};
use oxap_provider_catalog::{Catalog, EnvironmentValue};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{json, Value};

use crate::endpoint::{read_line, EndpointError, DEFAULT_FRAME_LIMIT, DEFAULT_SHUTDOWN};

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

enum Next {
    Line(Vec<u8>),
    End(Result<(), EndpointError>),
}

struct Sink<W> {
    out: Mutex<(W, std::io::Result<()>)>,
    live: Mutex<usize>,
    settled: Condvar,
}

impl<W: Write> Sink<W> {
    fn line(&self, line: &str) {
        let mut out = self.out.lock().unwrap_or_else(PoisonError::into_inner);
        if out.1.is_ok() {
            out.1 = writeln!(out.0, "{line}").and_then(|()| out.0.flush());
        }
    }

    fn broken(&self) -> std::io::Result<()> {
        let mut out = self.out.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(&mut out.1, Ok(()))
    }

    fn live(&self, change: isize) {
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        *live = live.saturating_add_signed(change);
        self.settled.notify_all();
    }
}

pub struct ProviderStdio {
    pub settle: Duration,
    sender: mpsc::Sender<Next>,
    next: mpsc::Receiver<Next>,
}

impl Default for ProviderStdio {
    fn default() -> Self {
        let (sender, next) = mpsc::channel();
        ProviderStdio {
            settle: DEFAULT_SHUTDOWN,
            sender,
            next,
        }
    }
}

impl ProviderStdio {
    pub fn stopper(&self) -> impl Fn() + Send + Sync + 'static {
        let sender = self.sender.clone();
        move || {
            let _ = sender.send(Next::End(Ok(())));
        }
    }

    pub fn serve<W: Write + Send + 'static>(
        self,
        runner: Arc<Runner>,
        mut input: impl BufRead + Send + 'static,
        output: W,
    ) -> Result<(), EndpointError> {
        let reader = self.sender;
        std::thread::spawn(move || loop {
            let next = match read_line(&mut input, DEFAULT_FRAME_LIMIT) {
                Ok(Some(line)) => Next::Line(line),
                Ok(None) => Next::End(Ok(())),
                Err(err) => Next::End(Err(err)),
            };
            let ended = matches!(next, Next::End(_));
            if reader.send(next).is_err() || ended {
                return;
            }
        });
        let sink = Arc::new(Sink {
            out: Mutex::new((output, Ok(()))),
            live: Mutex::new(0),
            settled: Condvar::new(),
        });
        loop {
            let line = match self.next.recv() {
                Ok(Next::Line(line)) => line,
                Ok(Next::End(Err(err))) => return Err(err),
                Ok(Next::End(Ok(()))) | Err(_) => break,
            };
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            if let Some(launch) = answer(&runner, &line, &|line| sink.line(line))? {
                sink.live(1);
                let (runner, sink) = (runner.clone(), sink.clone());
                std::thread::spawn(move || {
                    runner.stream(launch, &|| false, &mut |envelope| {
                        sink.line(&envelope.to_json())
                    });
                    sink.live(-1);
                });
            }
            sink.broken()?;
        }
        let live = sink.live.lock().unwrap_or_else(PoisonError::into_inner);
        let (live, waited) = sink
            .settled
            .wait_timeout_while(live, self.settle, |live| *live > 0)
            .unwrap_or_else(PoisonError::into_inner);
        drop(live);
        if waited.timed_out() {
            return Err(EndpointError::ShutdownStalled);
        }
        Ok(sink.broken()?)
    }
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
    out: &dyn Fn(&str),
) -> Result<Option<Launch>, EndpointError> {
    let malformed = |detail: &str| EndpointError::MalformedLine(detail.into());
    let shape: Value = serde_json::from_slice(line)
        .map_err(|err| EndpointError::MalformedLine(err.to_string()))?;
    let Some(object) = shape.as_object() else {
        return Err(malformed("the line is not a JSON object"));
    };
    let id = object.get("id").and_then(Value::as_str).unwrap_or_default();
    if !object.contains_key("protocol") {
        let Some(control) = object.get("control").and_then(Value::as_str) else {
            return Err(malformed("the line declares neither protocol nor control"));
        };
        let (code, message) = match control {
            "specimen" => ("unsupported", "this endpoint emits no specimens"),
            _ => (
                "unsupported_control",
                "this endpoint serves no such control",
            ),
        };
        let answer = json!({"control": format!("{control}.error"), "id": id, "code": code, "message": message});
        out(&answer.to_string());
        return Ok(None);
    }
    if id.is_empty() {
        return Err(malformed("the envelope names no id to answer"));
    }
    let emit = |envelope: oxap_inference_serve::Envelope| out(&envelope.to_json());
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
    Ok(runner.create(id, &request, &mut |envelope| emit(envelope)))
}
