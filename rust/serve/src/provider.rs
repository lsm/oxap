use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use oxap_auth::{keychain_service, AuthStore, ProviderAuth, SystemKeychain};
use oxap_inference_serve::{
    CreateRequest, Launch, Runner, State, CODE_INVALID_REQUEST, CODE_PROTOCOL_VIOLATION, PROFILE,
    PROTOCOL, VERSION,
};
use oxap_protocol::{RETIRED_PROTOCOL, RETIRED_VERSION};
use oxap_provider::{Discoverer, DiscoveryMode, ListingCache};
use oxap_provider_catalog::{api_key_from_names, Catalog, EnvironmentValue, StoredCredential};
use oxap_validation::ProviderValidator;
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{json, Value};

use crate::described::{self, DESCRIBE, MODELS};
use crate::endpoint::{
    read_line, write_lines, EndpointError, Out, DEFAULT_FRAME_LIMIT, DEFAULT_SHUTDOWN,
    DEFAULT_WRITE_STALL, WRITE_QUEUE,
};

const CREATE: &str = "inference.create.request";
const CANCEL: &str = "inference.cancel.request";
const SYNC: &str = "inference.sync.request";

type Held = Mutex<HashMap<String, (Arc<Mutex<State>>, Arc<AtomicBool>)>>;

fn lock<T>(held: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn environment_runner() -> Runner {
    let environment: Vec<EnvironmentValue> = std::env::vars_os()
        .filter_map(|(name, value)| {
            Some(EnvironmentValue::new(
                name.into_string().ok()?,
                value.into_string().ok()?,
            ))
        })
        .collect();
    let store = std::env::var_os("HOME")
        .and_then(|home| {
            AuthStore::load_default(home.as_ref(), &SystemKeychain, &keychain_service()).ok()
        })
        .unwrap_or_default();
    stored_runner(environment, store)
}

fn stored_credential(store: &AuthStore, id: &str) -> Option<StoredCredential> {
    Some(match store.providers.get(id)? {
        ProviderAuth::ApiKey { key, .. } => StoredCredential {
            api_key: Some(key.clone()),
            oauth_access: None,
        },
        ProviderAuth::OAuth { access, .. } => StoredCredential {
            api_key: None,
            oauth_access: Some(access.clone()),
        },
    })
}

fn stored_region(store: &AuthStore, id: &str) -> Option<String> {
    match store.providers.get(id)? {
        ProviderAuth::ApiKey { region, .. } => region.clone(),
        ProviderAuth::OAuth { provider_data, .. } => provider_data
            .as_deref()?
            .strip_prefix("region:")
            .map(str::to_owned),
    }
}

pub fn stored_environment(
    catalog: &Catalog,
    mut environment: Vec<EnvironmentValue>,
    store: &AuthStore,
) -> Vec<EnvironmentValue> {
    for id in store.providers.keys() {
        let name = catalog.region_env(id).to_owned();
        let named = environment
            .iter()
            .find(|held| held.name == name)
            .is_some_and(|held| !catalog.region_from_value(id, &held.value).is_empty());
        if name.is_empty()
            || named
            || api_key_from_names(&environment, catalog.credential_env(id)).is_some()
        {
            continue;
        }
        let Some(region) = stored_region(store, id)
            .map(|region| catalog.region_from_value(id, &region))
            .filter(|region| !region.is_empty())
        else {
            continue;
        };
        environment.retain(|held| held.name != name);
        environment.push(EnvironmentValue::new(name, region));
    }
    environment
}

pub fn stored_runner(environment: Vec<EnvironmentValue>, store: AuthStore) -> Runner {
    let catalog = Catalog::embedded().clone();
    let environment = stored_environment(&catalog, environment, &store);
    let found = Discoverer {
        catalog: &catalog,
        environment: &environment,
        stored: &|id| stored_credential(&store, id),
        cache: ListingCache { dir: None },
    }
    .discover(DiscoveryMode::ForceFetch);
    Runner {
        catalog,
        environment,
        models: found.models,
        key_refused: found.key_refused,
        stored: Some(Box::new(move |id| stored_credential(&store, id))),
        ..Runner::default()
    }
}

enum Next {
    Line(Vec<u8>),
    Failed,
    End(Result<(), EndpointError>),
}

struct Sink {
    out: Mutex<Option<Out>>,
    failure: Mutex<Option<EndpointError>>,
    wake: mpsc::Sender<Next>,
    live: Mutex<usize>,
    settled: Condvar,
}

impl Sink {
    fn line(&self, line: &str) {
        let out = self
            .out
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let sent = out.map_or(Ok(()), |out| out.send(line.as_bytes().to_vec()));
        if let Err(err) = sent {
            let mut failure = self.failure.lock().unwrap_or_else(PoisonError::into_inner);
            if failure.is_none() {
                *failure = Some(err);
                let _ = self.wake.send(Next::Failed);
            }
        }
    }

    fn broken(&self) -> Result<(), EndpointError> {
        let failure = self
            .failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        failure.map_or(Ok(()), Err)
    }

    fn live(&self, change: isize) {
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        *live = live.saturating_add_signed(change);
        self.settled.notify_all();
    }
}

pub struct ProviderStdio {
    pub settle: Duration,
    pub write_stall: Duration,
    sender: mpsc::Sender<Next>,
    next: mpsc::Receiver<Next>,
}

impl Default for ProviderStdio {
    fn default() -> Self {
        let (sender, next) = mpsc::channel();
        ProviderStdio {
            settle: DEFAULT_SHUTDOWN,
            write_stall: DEFAULT_WRITE_STALL,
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

    pub fn serve(
        self,
        runner: Arc<Runner>,
        mut input: impl BufRead + Send + 'static,
        output: impl Write + Send + 'static,
    ) -> Result<(), EndpointError> {
        let reader = self.sender.clone();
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
        let (sender, lines) = mpsc::sync_channel(WRITE_QUEUE);
        let (written, writer) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = written.send(write_lines(output, &lines));
        });
        let validator =
            ProviderValidator::new().map_err(|err| std::io::Error::other(err.to_string()))?;
        let sink = Arc::new(Sink {
            out: Mutex::new(Some(Out {
                sender,
                limit: DEFAULT_FRAME_LIMIT,
                stall: self.write_stall,
            })),
            failure: Mutex::new(None),
            wake: self.sender,
            live: Mutex::new(0),
            settled: Condvar::new(),
        });
        let held: Arc<Held> = Arc::default();
        loop {
            let line = match self.next.recv() {
                Ok(Next::Line(line)) => line,
                Ok(Next::Failed) => return sink.broken(),
                Ok(Next::End(Err(err))) => return Err(err),
                Ok(Next::End(Ok(()))) | Err(_) => break,
            };
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let out = |line: &str| sink.line(line);
            if let Some(launch) = answer(&runner, &validator, &held, &line, &out)? {
                sink.live(1);
                let inference = lock(&launch.state).inference_id().to_owned();
                let cancelled = Arc::new(AtomicBool::new(false));
                lock(&held).insert(inference.clone(), (launch.state.clone(), cancelled.clone()));
                let (runner, sink, held) = (runner.clone(), sink.clone(), held.clone());
                std::thread::spawn(move || {
                    let cancelled = || cancelled.load(Ordering::SeqCst);
                    runner.stream(launch, &cancelled, &mut |envelope| {
                        sink.line(&envelope.to_json())
                    });
                    lock(&held).remove(&inference);
                    sink.live(-1);
                });
            }
            sink.broken()?;
        }
        let deadline = Instant::now() + self.settle;
        let live = sink.live.lock().unwrap_or_else(PoisonError::into_inner);
        let (live, waited) = sink
            .settled
            .wait_timeout_while(live, self.settle, |live| *live > 0)
            .unwrap_or_else(PoisonError::into_inner);
        drop(live);
        if waited.timed_out() {
            return Err(EndpointError::ShutdownStalled);
        }
        sink.out
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        sink.broken()?;
        match writer.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(written) => Ok(written?),
            Err(_) => Err(EndpointError::ShutdownStalled),
        }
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
    inference_id: Option<String>,
    payload: Option<Box<RawValue>>,
}

fn answer(
    runner: &Runner,
    validator: &ProviderValidator,
    held: &Held,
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
    let refusal = if inbound.protocol == RETIRED_PROTOCOL && inbound.version == RETIRED_VERSION {
        Some((
            "unsupported_version",
            format!("{RETIRED_PROTOCOL} {RETIRED_VERSION} is retired; this endpoint speaks {PROTOCOL} {VERSION}"),
        ))
    } else if inbound.protocol != PROTOCOL || inbound.profile != PROFILE {
        Some((
            CODE_PROTOCOL_VIOLATION,
            format!("this endpoint serves {PROTOCOL} {VERSION} {PROFILE} only"),
        ))
    } else if inbound.version != VERSION {
        Some(("unsupported_version", "unsupported protocol version".into()))
    } else if ![CREATE, CANCEL, SYNC, DESCRIBE, MODELS].contains(&inbound.kind.as_str()) {
        Some((
            CODE_INVALID_REQUEST,
            "this envelope is not accepted by the implementation in its current state".into(),
        ))
    } else {
        let checked = validator.validate(line, "");
        checked
            .diagnostics
            .into_iter()
            .next()
            .map(|diagnostic| (CODE_INVALID_REQUEST, diagnostic.message))
    };
    if let Some((code, message)) = refusal {
        emit(runner.ids.error(Some(id), code, &message));
        return Ok(None);
    }
    let scope = inbound.inference_id.as_deref();
    let target = scope.and_then(|scope| lock(held).get(scope).cloned());
    if inbound.kind == CANCEL {
        let Some(scope) = scope else {
            let message = "a cancel must name the inference it targets";
            emit(runner.ids.error(Some(id), CODE_INVALID_REQUEST, message));
            return Ok(None);
        };
        let accepted = target
            .as_ref()
            .is_some_and(|(state, _)| !lock(state).terminal());
        let payload = json!({ "accepted": accepted });
        emit(
            runner
                .ids
                .reply("inference.cancel.response", Some(id), Some(scope), &payload),
        );
        if let Some((_, cancelled)) = target {
            cancelled.store(true, Ordering::SeqCst);
        }
        return Ok(None);
    }
    if inbound.kind == SYNC {
        let snapshot = target.and_then(|(state, _)| lock(&state).snapshot());
        let payload =
            snapshot.map_or_else(|| json!({}), |snapshot| json!({ "snapshot": snapshot }));
        emit(
            runner
                .ids
                .reply("inference.sync.response", Some(id), scope, &payload),
        );
        return Ok(None);
    }
    if inbound.kind == DESCRIBE || inbound.kind == MODELS {
        let payload = object.get("payload").cloned().unwrap_or_default();
        out(&described::answer(runner, id, &inbound.kind, &payload));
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
