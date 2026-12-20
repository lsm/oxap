use std::collections::HashMap;
#[cfg(oxap_grant_channel)]
use std::collections::HashSet;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use oxap_auth::{
    anthropic, codex, copilot, keychain_service, AuthStore, HttpTransport, LoginError,
    ProviderAuth, RefreshError, RefreshLock, SystemKeychain,
};
#[cfg(not(oxap_grant_channel))]
use oxap_inference_serve::CODE_UNSUPPORTED_FEATURE;
use oxap_inference_serve::{
    CreateRequest, Launch, OAuthCredential, Part, Runner, State, TerminalBlock,
    CODE_INVALID_REQUEST, CODE_PROTOCOL_VIOLATION, CODE_PROVIDER_UNAVAILABLE, PROFILE, PROTOCOL,
    VERSION,
};
#[cfg(oxap_grant_channel)]
use oxap_inference_serve::{CODE_CREDENTIAL_REJECTED, CODE_MODEL_NOT_FOUND};
use oxap_protocol::{RETIRED_PROTOCOL, RETIRED_VERSION};
use oxap_provider::{
    fetch_usage, refresh_models_dev_cache, Discoverer, Discovery, DiscoveryMode, ListedModel,
    ListingCache, Model, UsageClock,
};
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
const GRANT: &str = "provider.credential.grant.request";
const GRANTED: &str = "provider.credential.grant.response";
const COPILOT: &str = "github-copilot";
#[cfg(oxap_grant_channel)]
const GRANT_TTL_MS: i64 = 300_000;
const STARTUP_WAIT: Duration = Duration::from_secs(2);
const STALE_RELOAD: Duration = Duration::from_secs(30);
const EXCLUDED: &[&str] = if crate::grant::SUPPORTED {
    &[
        "provider.credential.grant.channel",
        "provider.credential.grant.response",
    ]
} else {
    &[]
};
const SPECIMEN_INFERENCE: &str = "specimen-inference";
const SPECIMENS: [&str; 12] = [
    "provider.describe.response",
    "provider.models.list.response",
    "inference.create.response",
    "inference.started",
    "inference.part.started",
    "inference.part.delta",
    "inference.part.ended",
    "inference.completed",
    "inference.failed",
    "inference.cancel.response",
    "inference.sync.response",
    "error",
];

type Held = Mutex<HashMap<String, (Arc<Mutex<State>>, Arc<AtomicBool>)>>;
#[cfg(oxap_grant_channel)]
type Nonces = Mutex<HashSet<String>>;

#[cfg(oxap_grant_channel)]
struct Grant {
    request: String,
    provider: String,
    nonce: String,
    ttl_ms: i64,
    channel: crate::grant::Channel,
}

#[cfg(oxap_grant_channel)]
#[derive(Deserialize)]
struct GrantAsked {
    provider_id: String,
    nonce: String,
    ttl_ms: Option<i64>,
}

fn lock<T>(held: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

type Load = Box<dyn Fn() -> Runner + Send + Sync>;

pub struct Served {
    runner: Mutex<Arc<Runner>>,
    generation: Mutex<u64>,
    loaded: Condvar,
    reloading: AtomicBool,
    again: AtomicBool,
    models_dev_started: AtomicBool,
    claimed: Mutex<Option<Instant>>,
    load: Option<Load>,
}

struct Releasing(Arc<Served>);

impl Drop for Releasing {
    fn drop(&mut self) {
        self.0.runner().grants.release();
    }
}

impl Served {
    fn new(runner: Arc<Runner>, load: Option<Load>) -> Arc<Served> {
        Arc::new(Served {
            runner: Mutex::new(runner),
            generation: Mutex::new(0),
            loaded: Condvar::new(),
            reloading: AtomicBool::new(false),
            again: AtomicBool::new(false),
            models_dev_started: AtomicBool::new(false),
            claimed: Mutex::new(None),
            load,
        })
    }

    pub fn runner(&self) -> Arc<Runner> {
        lock(&self.runner).clone()
    }

    pub fn wait(&self, past: u64, timeout: Duration) -> u64 {
        let generation = lock(&self.generation);
        let (generation, _) = self
            .loaded
            .wait_timeout_while(generation, timeout, |generation| *generation <= past)
            .unwrap_or_else(PoisonError::into_inner);
        *generation
    }

    fn install(self: &Arc<Self>, mut runner: Runner) {
        let current = self.runner();
        runner.ids = current.ids.clone();
        runner.grants = current.grants.clone();
        runner.usage = current.usage.clone();
        runner.rates = current.rates.clone();
        let served = Arc::downgrade(self);
        runner.reload = Some(Box::new(move || {
            if let Some(served) = served.upgrade() {
                served.stale();
            }
        }));
        *lock(&self.runner) = Arc::new(runner);
    }

    fn stale(self: &Arc<Self>) {
        let mut claimed = lock(&self.claimed);
        if claimed.is_some_and(|at| at.elapsed() < STALE_RELOAD) {
            return;
        }
        *claimed = Some(Instant::now());
        drop(claimed);
        self.reload();
    }

    fn reload(self: &Arc<Self>) {
        self.again.store(true, Ordering::SeqCst);
        if self.reloading.swap(true, Ordering::SeqCst) {
            return;
        }
        let served = self.clone();
        std::thread::spawn(move || served.reloads());
    }

    fn reloads(self: &Arc<Self>) {
        let Some(load) = &self.load else {
            return;
        };
        loop {
            self.again.store(false, Ordering::SeqCst);
            self.install(load());
            *lock(&self.generation) += 1;
            self.loaded.notify_all();
            self.refresh_models_dev();
            if self.again.load(Ordering::SeqCst) {
                continue;
            }
            self.reloading.store(false, Ordering::SeqCst);
            if !self.again.load(Ordering::SeqCst) || self.reloading.swap(true, Ordering::SeqCst) {
                return;
            }
        }
    }

    fn refresh_models_dev(self: &Arc<Self>) {
        if self.models_dev_started.load(Ordering::Relaxed) {
            return;
        }
        let runner = self.runner();
        if !runner.models.iter().any(|listed| {
            runner
                .catalog
                .provider(&listed.model.provider)
                .is_some_and(|row| !row.models_dev.is_empty())
        }) {
            return;
        }
        let Some(home) = runner
            .environment
            .iter()
            .find(|entry| entry.name == "HOME" && !entry.value.is_empty())
        else {
            return;
        };
        self.models_dev_started.store(true, Ordering::Relaxed);
        let home = std::path::PathBuf::from(&home.value);
        let served = Arc::downgrade(self);
        std::thread::spawn(move || {
            if refresh_models_dev_cache(&home, Catalog::embedded()) {
                if let Some(served) = served.upgrade() {
                    served.reload();
                }
            }
        });
    }
}

pub fn environment_served() -> Arc<Served> {
    let environment: Vec<EnvironmentValue> = std::env::vars_os()
        .filter_map(|(name, value)| {
            Some(EnvironmentValue::new(
                name.into_string().ok()?,
                value.into_string().ok()?,
            ))
        })
        .collect();
    let served = served_with_credential(
        environment,
        || {
            std::env::var_os("HOME")
                .filter(|home| !home.is_empty())
                .map(|home| {
                    let home = std::path::Path::new(&home);
                    let mut store =
                        AuthStore::load_default(home, &SystemKeychain, &keychain_service())
                            .unwrap_or_default();
                    codex::import_cli(&mut store, home, &SystemKeychain);
                    store
                })
                .unwrap_or_default()
        },
        ProviderCredentials {
            copilot: system_credential(
                COPILOT,
                copilot::allows_inference_url,
                |token, data| copilot::refresh(&HttpTransport::new()?, token, data),
                |access, _| access,
            ),
            anthropic: system_credential(
                "anthropic",
                |_, url| Catalog::embedded().matches_oauth_base_url("anthropic", url),
                |token, _| {
                    let renewed = anthropic::refresh(&HttpTransport::new()?, token)?;
                    Ok(ProviderAuth::OAuth {
                        access: renewed.access,
                        refresh: renewed.refresh,
                        expires: renewed.expires,
                        provider_data: None,
                    })
                },
                |access, _| access,
            ),
            codex: system_credential(
                "openai-codex",
                |_, url| Catalog::embedded().matches_oauth_base_url("openai-codex", url),
                |token, data| codex::refresh(&HttpTransport::new()?, token, data),
                |access, account| (access, account),
            ),
            codex_version: std::env::var_os("HOME")
                .filter(|home| !home.is_empty())
                .and_then(|home| codex::client_version(std::path::Path::new(&home))),
        },
    );
    served.wait(0, STARTUP_WAIT);
    served
}

#[derive(Clone, Default)]
struct ProviderCredentials {
    copilot: Option<OAuthCredential>,
    anthropic: Option<OAuthCredential>,
    codex: Option<OAuthCredential<(String, Option<String>)>>,
    codex_version: Option<String>,
}

fn system_credential<T: 'static>(
    id: &'static str,
    allows: fn(Option<&str>, &str) -> bool,
    refresh: fn(&str, Option<&str>) -> Result<ProviderAuth, LoginError>,
    output: fn(String, Option<String>) -> T,
) -> Option<OAuthCredential<T>> {
    static RENEWAL: LazyLock<RefreshLock> = LazyLock::new(RefreshLock::default);
    let home = PathBuf::from(std::env::var_os("HOME").filter(|home| !home.is_empty())?);
    let service = keychain_service();
    Some(Arc::new(move |url, rejected| {
        let auth = RENEWAL
            .oauth_for_inference(
                &home,
                &service,
                id,
                rejected,
                |data| allows(data, url),
                refresh,
            )
            .map_err(|error| match error {
                RefreshError::OriginMismatch => {
                    io::Error::new(io::ErrorKind::PermissionDenied, error)
                }
                _ => io::Error::other(error),
            })?;
        let account = (id == "openai-codex")
            .then(|| codex::stored_account_id(&auth))
            .flatten();
        match auth {
            ProviderAuth::OAuth { access, .. } => Ok(output(access, account)),
            ProviderAuth::ApiKey { .. } => {
                Err(io::Error::other(RefreshError::NoStoredLogin(id.to_owned())))
            }
        }
    }))
}

pub fn stored_served(
    environment: Vec<EnvironmentValue>,
    store: impl Fn() -> AuthStore + Send + Sync + 'static,
) -> Arc<Served> {
    served_with_credential(environment, store, ProviderCredentials::default())
}

fn served_with_credential(
    environment: Vec<EnvironmentValue>,
    store: impl Fn() -> AuthStore + Send + Sync + 'static,
    credentials: ProviderCredentials,
) -> Arc<Served> {
    let build = move |discover| runner(environment.clone(), store(), credentials.clone(), discover);
    let awaiting = build(false);
    let load = move || build(true);
    let served = Served::new(Arc::default(), Some(Box::new(load)));
    served.install(awaiting);
    served.reload();
    served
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
    runner(environment, store, ProviderCredentials::default(), true)
}

fn copilot_models(catalog: &Catalog, store: &AuthStore) -> Vec<ListedModel> {
    let Some(ProviderAuth::OAuth { provider_data, .. }) = store.providers.get(COPILOT) else {
        return Vec::new();
    };
    let Some((base_url, ids)) = copilot::stored_models(provider_data.as_deref()) else {
        return Vec::new();
    };
    ids.into_iter()
        .map(|id| ListedModel {
            model: Model {
                name: id.clone(),
                api: catalog.wire_for_model(COPILOT, &id).to_owned(),
                provider: COPILOT.to_owned(),
                base_url: Some(base_url.clone()),
                context_window: 128_000,
                max_tokens: 16_384,
                id: id.clone(),
                ..Model::default()
            },
            name: id,
            context_window: 128_000,
            image_input: false,
            discovered: false,
            published: Default::default(),
        })
        .collect()
}

fn runner(
    environment: Vec<EnvironmentValue>,
    store: AuthStore,
    credentials: ProviderCredentials,
    discover: bool,
) -> Runner {
    let mut catalog = Catalog::embedded().clone();
    let environment = stored_environment(&catalog, environment, &store);
    let listing_credential = credentials.anthropic.as_ref().and_then(|resolve| {
        if catalog
            .api_key_for_provider(&environment, "anthropic")
            .is_some()
        {
            return None;
        }
        let url = catalog.resolve_base_url(&environment, "anthropic", "anthropic-messages", "")?;
        catalog
            .matches_oauth_base_url("anthropic", &url)
            .then_some((resolve, url))
    });
    let config = oxap_provider::custom::load_strict(&catalog, &environment);
    let overrides_unreadable = config.is_none();
    let config = config.unwrap_or_default();
    let configured_providers = config
        .providers
        .iter()
        .map(|custom| custom.row.id.clone())
        .chain(config.overrides.iter().map(|held| held.id.clone()))
        .collect();
    let overrides: Vec<_> = config
        .overrides
        .iter()
        .filter(|held| held.apply(&mut catalog, &environment))
        .collect();
    let customs = config.providers;
    catalog
        .providers
        .extend(customs.iter().map(|custom| custom.row.clone()));
    let discoverer = Discoverer {
        catalog: &catalog,
        environment: &environment,
        stored: &|id| {
            let mut credential = stored_credential(&store, id)?;
            if let Some((resolve, url)) = listing_credential
                .as_ref()
                .filter(|_| id == "anthropic" && credential.oauth_access.is_some())
            {
                credential.oauth_access = resolve(url, None).ok();
            }
            Some(credential)
        },
        cache: ListingCache { dir: None },
    };
    let mut found = match discover {
        true => discoverer.discover(DiscoveryMode::ForceFetch),
        false => Discovery::default(),
    };
    found.models.extend(copilot_models(&catalog, &store));
    for held in overrides {
        if held.id == "openai-codex" {
            let wire = catalog
                .provider(&held.id)
                .map_or("", |row| row.first_implemented_wire());
            let named = held.model_ids();
            let named = named.filter_map(|model| discoverer.catalog_model(&held.id, wire, model));
            found.models.extend(named);
        }
        held.narrow(&mut found.models);
    }
    for custom in &customs {
        let listing = discover.then(|| discoverer.custom_listing(&custom.row.id));
        found
            .models
            .extend(custom.models(listing.flatten().as_deref()));
    }
    let codex_account_id = store
        .providers
        .get("openai-codex")
        .and_then(codex::stored_account_id);
    Runner {
        catalog,
        environment,
        models: found.models,
        key_refused: found.key_refused,
        stored: Some(Box::new(move |id| stored_credential(&store, id))),
        copilot_credential: credentials.copilot,
        anthropic_credential: credentials.anthropic,
        codex_credential: credentials.codex,
        codex_version: credentials.codex_version,
        codex_account_id,
        configured_providers,
        overrides_unreadable,
        ..Runner::default()
    }
}

enum Next {
    Line(Vec<u8>),
    Failed,
    End(Result<(), EndpointError>),
}

enum Stop {
    Input(Result<(), EndpointError>),
    Output(EndpointError),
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
        self.line_until(line, || false);
    }

    fn line_until(&self, line: &str, finished: impl Fn() -> bool) {
        let out = self
            .out
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let sent = out.map_or(Ok(()), |out| {
            out.send_until(line.as_bytes().to_vec(), finished)
        });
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
    pub specimens: bool,
    sender: mpsc::Sender<Next>,
    next: mpsc::Receiver<Next>,
}

impl Default for ProviderStdio {
    fn default() -> Self {
        let (sender, next) = mpsc::channel();
        ProviderStdio {
            settle: DEFAULT_SHUTDOWN,
            write_stall: DEFAULT_WRITE_STALL,
            specimens: false,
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
        input: impl BufRead + Send + 'static,
        output: impl Write + Send + 'static,
    ) -> Result<(), EndpointError> {
        self.serve_reloading(Served::new(runner, None), input, output)
    }

    pub fn serve_reloading(
        self,
        served: Arc<Served>,
        mut input: impl BufRead + Send + 'static,
        output: impl Write + Send + 'static,
    ) -> Result<(), EndpointError> {
        let _releasing = Releasing(served.clone());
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
        let usage = std::cell::OnceCell::new();
        let held: Arc<Held> = Arc::default();
        #[cfg(oxap_grant_channel)]
        let nonces: Arc<Nonces> = Arc::default();
        #[cfg(oxap_grant_channel)]
        let closing = Arc::new(Mutex::new(None::<Instant>));
        let (stop, deadline) = std::thread::scope(|_scope| {
            let stop = loop {
                let line = match self.next.recv() {
                    Ok(Next::Line(line)) => line,
                    Ok(Next::Failed) => {
                        if let Err(err) = sink.broken() {
                            break Stop::Output(err);
                        }
                        continue;
                    }
                    Ok(Next::End(result)) => break Stop::Input(result),
                    Err(_) => break Stop::Input(Ok(())),
                };
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let out = |line: &str| sink.line(line);
                let runner = served.runner();
                let specimens = self.specimens;
                #[cfg(oxap_grant_channel)]
                let on_grant = |id: &str, payload| {
                    let Some(grant) = open_grant(&runner, &nonces, id, payload, &out) else {
                        return;
                    };
                    let (runner, sink) = (runner.clone(), sink.clone());
                    let (nonces, closing) = (nonces.clone(), closing.clone());
                    _scope.spawn(move || {
                        let response = settle(&runner, grant, &closing, &nonces);
                        sink.line_until(&response, || {
                            lock(&closing).is_some_and(|deadline| Instant::now() >= deadline)
                        });
                    });
                };
                #[cfg(not(oxap_grant_channel))]
                let on_grant = |id: &str, _| {
                    out(&refused_grant(
                        &runner,
                        id,
                        CODE_UNSUPPORTED_FEATURE,
                        "this endpoint cannot open a credential channel",
                    ));
                };
                let dispatch = |id: &str, request| match request {
                    Request::Grant(payload) => on_grant(id, payload),
                    Request::Usage(query) => {
                        let usage = usage
                            .get_or_init(|| usage_worker(served.clone(), Arc::downgrade(&sink)));
                        sink.live(1);
                        if usage.try_send((id.to_owned(), query)).is_err() {
                            sink.live(-1);
                            out(&runner
                                .ids
                                .error(
                                    Some(id),
                                    "resource_exhausted",
                                    "too many pending usage requests",
                                )
                                .to_json());
                        }
                    }
                };
                let accepted =
                    match answer(&runner, &validator, &held, dispatch, specimens, &line, &out) {
                        Ok(accepted) => accepted,
                        Err(err) => break Stop::Input(Err(err)),
                    };
                if let Some(launch) = accepted {
                    sink.live(1);
                    let inference = lock(&launch.state).inference_id().to_owned();
                    let cancelled = Arc::new(AtomicBool::new(false));
                    lock(&held)
                        .insert(inference.clone(), (launch.state.clone(), cancelled.clone()));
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
                if let Err(err) = sink.broken() {
                    break Stop::Output(err);
                }
            };
            let deadline = match stop {
                Stop::Input(_) => Instant::now() + self.settle,
                Stop::Output(_) => Instant::now(),
            };
            #[cfg(oxap_grant_channel)]
            {
                *lock(&closing) = Some(deadline);
            }
            (stop, deadline)
        });
        let input_result = match stop {
            Stop::Input(result) => result,
            Stop::Output(err) => return Err(err),
        };
        if input_result.is_ok() {
            let live = sink.live.lock().unwrap_or_else(PoisonError::into_inner);
            let (_live, waited) = sink
                .settled
                .wait_timeout_while(
                    live,
                    deadline.saturating_duration_since(Instant::now()),
                    |live| *live > 0,
                )
                .unwrap_or_else(PoisonError::into_inner);
            if waited.timed_out() {
                return Err(EndpointError::ShutdownStalled);
            }
        }
        sink.out
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let written = writer.recv_timeout(deadline.saturating_duration_since(Instant::now()));
        input_result?;
        sink.broken()?;
        match written {
            Ok(written) => Ok(written?),
            Err(_) => Err(EndpointError::ShutdownStalled),
        }
    }
}

fn emit_specimens(runner: &Runner, id: &str, out: &dyn Fn(&str)) {
    let accepted =
        json!({"control": "specimen.accepted", "id": id, "types": SPECIMENS, "excluded": EXCLUDED});
    out(&accepted.to_string());
    out(&described::answer(runner, id, DESCRIBE, &Value::Null));
    out(&described::answer(runner, id, MODELS, &Value::Null));
    let model_ref = "specimen/anthropic-messages@specimen-model";
    let mut state = State::new(runner.ids.clone(), SPECIMEN_INFERENCE, model_ref);
    let failure = "a specimen instance of this envelope, not a real failure";
    let ended = json!({"part_index": 0, "part_kind": "text", "text": "specimen"});
    let inference = [
        state.accepted(id, "never"),
        state.started(runner.clock()()),
        state.part(
            Part::Started,
            &json!({"part_index": 0, "part_kind": "text"}),
        ),
        state.part(Part::Delta, &json!({"part_index": 0, "delta": "spec"})),
        state.part(Part::Ended, &ended),
        state.completed("stop", &[TerminalBlock::Text("specimen".into())]),
        state.failed(CODE_PROVIDER_UNAVAILABLE, failure),
    ];
    let scope = Some(SPECIMEN_INFERENCE);
    let cancelled = json!({"accepted": true});
    let replies = [
        runner
            .ids
            .reply("inference.cancel.response", Some(id), scope, &cancelled),
        runner
            .ids
            .reply("inference.sync.response", Some(id), scope, &json!({})),
        runner
            .ids
            .error(Some(id), CODE_PROVIDER_UNAVAILABLE, failure),
    ];
    for envelope in inference.into_iter().flatten().chain(replies) {
        out(&envelope.to_json());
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

const USAGE: &str = "provider.usage.request";

enum Request {
    Grant(Value),
    Usage(UsageQuery),
}

#[derive(Deserialize)]
struct UsageQuery {
    provider_id: Option<String>,
    credential_ref: Option<String>,
}

fn usage_worker(
    served: Arc<Served>,
    sink: std::sync::Weak<Sink>,
) -> mpsc::SyncSender<(String, UsageQuery)> {
    let (sender, requests) = mpsc::sync_channel::<(String, UsageQuery)>(15);
    std::thread::spawn(move || {
        for (id, query) in requests {
            let Some(sink) = sink.upgrade() else { break };
            let runner = served.runner();
            let response = usage_reply(&runner, &id, query);
            sink.line(&response.to_json());
            sink.live(-1);
        }
    });
    sender
}

fn usage_reply(runner: &Runner, id: &str, query: UsageQuery) -> oxap_inference_serve::Envelope {
    let readings = if let Some(reference) = query.credential_ref {
        match runner.granted_usage(query.provider_id.as_deref().unwrap_or_default(), &reference) {
            Ok(reading) => vec![reading],
            Err(error) => return runner.ids.error(Some(id), error.code, &error.message),
        }
    } else {
        let ids = match query.provider_id.as_deref() {
            Some(provider)
                if runner.catalog.provider(provider).is_some()
                    || runner.usage_providers().contains(&provider) =>
            {
                vec![provider]
            }
            Some(_) => {
                return runner.ids.error(
                    Some(id),
                    oxap_inference_serve::CODE_MODEL_NOT_FOUND,
                    "no such provider",
                )
            }
            None => runner.usage_providers(),
        };
        ids.into_iter()
            .map(|provider| {
                static START: LazyLock<Instant> = LazyLock::new(Instant::now);
                let now = UsageClock {
                    monotonic_millis: START.elapsed().as_millis() as i64,
                    unix_seconds: runner.clock()().max(0) as u64 / 1000,
                };
                runner.usage(provider, now, &mut fetch_usage)
            })
            .collect()
    };
    runner.ids.reply(
        "provider.usage.response",
        Some(id),
        None,
        &json!({"providers": readings}),
    )
}

fn answer(
    runner: &Runner,
    validator: &ProviderValidator,
    held: &Held,
    dispatch: impl FnOnce(&str, Request),
    specimens: bool,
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
            "specimen" if !specimens => (
                "unsupported",
                "this endpoint was not started with --specimens",
            ),
            "specimen" if !lock(held).is_empty() => (
                "inference_active",
                "specimens are answered only on a connection with no active inference",
            ),
            "specimen" => {
                emit_specimens(runner, id, out);
                return Ok(None);
            }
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
    } else if ![CREATE, CANCEL, SYNC, DESCRIBE, MODELS, GRANT, USAGE]
        .contains(&inbound.kind.as_str())
    {
        Some((
            CODE_INVALID_REQUEST,
            "this envelope is not accepted by the implementation in its current state".into(),
        ))
    } else {
        let checked = validator.validate(line, "");
        let found = checked.diagnostics.into_iter().next();
        if let Some(diagnostic) = found.as_ref().filter(|_| inbound.kind == GRANT) {
            out(&refused_grant(
                runner,
                id,
                CODE_INVALID_REQUEST,
                &diagnostic.message,
            ));
            return Ok(None);
        }
        found.map(|diagnostic| (CODE_INVALID_REQUEST, diagnostic.message))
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
    if inbound.kind == USAGE {
        let query = inbound
            .payload
            .and_then(|raw| serde_json::from_str(raw.get()).ok());
        if let Some(query) = query {
            dispatch(id, Request::Usage(query));
        } else {
            emit(
                runner
                    .ids
                    .error(Some(id), CODE_INVALID_REQUEST, "invalid usage request"),
            );
        }
        return Ok(None);
    }
    if inbound.kind == GRANT {
        let payload = object.get("payload").cloned().unwrap_or_default();
        dispatch(id, Request::Grant(payload));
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

fn refused_grant(runner: &Runner, id: &str, code: &str, message: &str) -> String {
    let payload = json!({"accepted": false, "error": {"code": code, "message": message}});
    let refused = runner.ids.reply(GRANTED, Some(id), None, &payload);
    refused.to_json()
}

#[cfg(oxap_grant_channel)]
fn open_grant(
    runner: &Runner,
    nonces: &Nonces,
    id: &str,
    payload: Value,
    out: &dyn Fn(&str),
) -> Option<Grant> {
    let refuse = |code: &str, message: &str| {
        out(&refused_grant(runner, id, code, message));
        None
    };
    let Ok(asked) = serde_json::from_value::<GrantAsked>(payload) else {
        return refuse(CODE_INVALID_REQUEST, "envelope could not be decoded");
    };
    if !runner.grantable(&asked.provider_id) {
        return refuse(CODE_MODEL_NOT_FOUND, "no such provider");
    }
    if !lock(nonces).insert(asked.nonce.clone()) {
        return refuse(CODE_INVALID_REQUEST, "this nonce is already in flight");
    }
    let Ok(channel) = crate::grant::Channel::open() else {
        lock(nonces).remove(&asked.nonce);
        let message = "the endpoint could not open a credential channel";
        return refuse(CODE_CREDENTIAL_REJECTED, message);
    };
    let announced = json!({"nonce": asked.nonce, "channel": channel.path().to_string_lossy()});
    let kind = "provider.credential.grant.channel";
    out(&runner.ids.reply(kind, Some(id), None, &announced).to_json());
    Some(Grant {
        request: id.into(),
        provider: asked.provider_id,
        nonce: asked.nonce,
        ttl_ms: asked.ttl_ms.unwrap_or(GRANT_TTL_MS),
        channel,
    })
}

#[cfg(oxap_grant_channel)]
fn settle(
    runner: &Runner,
    grant: Grant,
    closing: &Mutex<Option<Instant>>,
    nonces: &Nonces,
) -> String {
    use crate::grant::{Refusal, ARRIVAL};
    let closed = || lock(closing).is_some();
    let received = grant
        .channel
        .receive(&grant.nonce, Instant::now() + ARRIVAL, &closed);
    lock(nonces).remove(&grant.nonce);
    let key = match received.map(String::from_utf8) {
        Ok(Ok(key)) => key,
        refused => {
            let message = match refused {
                Ok(Err(_)) => "the credential value must be valid UTF-8",
                Err(Refusal::Late) => "no credential arrived before the deadline",
                Err(Refusal::Cancelled) => "the connection closed before the credential arrived",
                _ => "the credential channel closed without a value",
            };
            return refused_grant(runner, &grant.request, CODE_CREDENTIAL_REJECTED, message);
        }
    };
    let Some(expires_at_ms) = runner.clock()().checked_add(grant.ttl_ms) else {
        return refused_grant(
            runner,
            &grant.request,
            CODE_INVALID_REQUEST,
            "ttl_ms makes the credential expiry unrepresentable",
        );
    };
    let reference = runner.grants.bind(&grant.provider, key, expires_at_ms);
    let payload =
        json!({"accepted": true, "credential_ref": reference, "expires_at_ms": expires_at_ms});
    let granted = runner
        .ids
        .reply(GRANTED, Some(&grant.request), None, &payload);
    granted.to_json()
}
