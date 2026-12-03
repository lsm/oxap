use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use oxap_binding::{FileStore, RunsFile};
use oxap_serve::endpoint::{Endpoint, EndpointOptions};
use oxap_serve::http::{self, HttpOptions};
use oxap_serve::login;
use oxap_serve::provider;
use oxap_serve::stdio::{serve_signalled, Signals, StdioOptions};
use oxap_serve::{tagged_ids, Hub, HubOptions, Registry, RegistryOptions};

const USAGE: &str = "usage: oap-rust-hub serve [--addr=A | --stdio] [--session-history=PATH] [--config=F] serves many sessions; oap-rust-hub serve agent [--backend=B] [--config=F] [--stdio] [--session-history=PATH] serves one; oap-rust-hub serve provider --stdio [--specimens] serves model-provider-core";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(rest) = args.strip_prefix(&["auth".to_owned(), "login".to_owned()]) {
        return login::run(rest);
    }
    if let Some(rest) = args.strip_prefix(&["auth".to_owned(), "providers".to_owned()]) {
        return login::run_providers(rest);
    }
    if let Some(rest) = args.strip_prefix(&["auth".to_owned(), "mcp-login".to_owned()]) {
        return login::run_mcp_login(rest);
    }
    if let Some(rest) = args.strip_prefix(&["auth".to_owned(), "mcp-status".to_owned()]) {
        return login::run_mcp_status(rest);
    }
    let Some(("serve", flags)) = args.split_first().map(|(verb, rest)| (verb.as_str(), rest))
    else {
        eprintln!(
            "{USAGE}; {}; {}; {}; {}",
            login::USAGE,
            login::PROVIDERS_USAGE,
            login::MCP_LOGIN_USAGE,
            login::MCP_STATUS_USAGE
        );
        return ExitCode::from(2);
    };
    if let Some((_, rest)) = flags.split_first().filter(|(role, _)| *role == "provider") {
        return serve_provider(rest);
    }
    let (agent, flags) = match flags.split_first() {
        Some((role, rest)) if role == "agent" => (true, rest),
        _ => (false, flags),
    };
    let mut stdio = agent;
    let mut history = None;
    let mut backend = "memory".to_owned();
    let mut config = None;
    let mut addr = None;
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        if flag == "--stdio" {
            stdio = true;
            continue;
        }
        let (name, value) = match flag.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (flag.as_str(), None),
        };
        if !matches!(name, "--session-history" | "--config")
            && !(agent && name == "--backend")
            && !(!agent && name == "--addr")
        {
            eprintln!("oap-rust-hub: unknown flag {flag:?}\n{USAGE}");
            return ExitCode::from(2);
        }
        let Some(value) = value.or_else(|| flags.next().cloned()) else {
            eprintln!("oap-rust-hub: flag {name} needs a value\n{USAGE}");
            return ExitCode::from(2);
        };
        match name {
            "--session-history" => history = Some(value),
            "--config" => config = Some(value),
            "--addr" => addr = Some(value),
            _ => backend = value,
        }
    }
    if stdio && addr.is_some() {
        eprintln!("oap-rust-hub: serve --stdio takes no listen address; --addr and --stdio are mutually exclusive");
        return ExitCode::from(2);
    }
    let mut options = HubOptions {
        report: Some(Arc::new(|line| eprintln!("oap-rust-hub: {line}"))),
        ..HubOptions::default()
    };
    let mut registry_options = RegistryOptions::default();
    if let Some(path) = history.filter(|path| !path.is_empty()) {
        registry_options.ids = Some(tagged_ids());
        match FileStore::open(Path::new(&path)) {
            Ok(store) => options.bindings = Some(Arc::new(store)),
            Err(err) => {
                eprintln!("oap-rust-hub: session history {path:?}: {err}");
                return ExitCode::FAILURE;
            }
        }
        match RunsFile::open(Path::new(&format!("{path}.runs"))) {
            Ok(runs) => options.runs = Some(Arc::new(runs)),
            Err(err) => {
                eprintln!("oap-rust-hub: run records {path:?}.runs: {err}");
                return ExitCode::FAILURE;
            }
        }
    }
    let registry = match config.filter(|path| !path.is_empty()) {
        None => Registry::default_registry_with(registry_options),
        Some(path) => match Registry::load_with(
            Path::new(&path),
            |name| std::env::var(name).ok(),
            registry_options,
        ) {
            Ok(registry) => registry,
            Err(err) => {
                eprintln!("oap-rust-hub: {err}");
                return ExitCode::FAILURE;
            }
        },
    };
    let hub = Hub::with_options(registry, options);
    let input = std::io::BufReader::new(std::io::stdin());
    let pending = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let served = if agent {
        Endpoint::new(
            &hub,
            EndpointOptions {
                adapter: backend,
                ..EndpointOptions::default()
            },
        )
        .map(Arc::new)
        .and_then(|endpoint| {
            let signalled = endpoint.clone();
            relay(move |count| signalled.signal(count), &pending);
            endpoint.run(input, std::io::stdout())
        })
        .map_err(|err| err.to_string())
    } else if stdio {
        let signals = Signals::new(&hub);
        let signalled = signals.clone();
        relay(move |count| signalled.signal(count), &pending);
        serve_signalled(&signals, input, std::io::stdout(), &StdioOptions::default())
            .map_err(|err| err.to_string())
    } else {
        let signals = http::Signals::new(&hub);
        let signalled = signals.clone();
        relay(move |count| signalled.signal(count), &pending);
        serve_on(
            &signals,
            &hub,
            &addr.unwrap_or_else(|| DEFAULT_ADDR.to_owned()),
        )
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    while pending.load(Ordering::SeqCst) > 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    for (session, err) in hub.close_sessions() {
        eprintln!("oap-rust-hub: close session {}: {err}", session.as_str());
    }
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("oap-rust-hub: {err}");
            ExitCode::FAILURE
        }
    }
}

fn serve_provider(flags: &[String]) -> ExitCode {
    let mut given: Vec<&str> = flags.iter().map(String::as_str).collect();
    given.sort_unstable();
    let specimens = given == ["--specimens", "--stdio"];
    if !specimens && given != ["--stdio"] {
        eprintln!("oap-rust-hub: serve provider takes --stdio and optionally --specimens\n{USAGE}");
        return ExitCode::from(2);
    }
    let mut served = provider::ProviderStdio::default();
    served.specimens = specimens;
    let stop = served.stopper();
    if let Err(err) = ctrlc::set_handler(stop) {
        eprintln!("oap-rust-hub: signals are not relayed: {err}");
    }
    let runner = provider::environment_served();
    let input = std::io::BufReader::new(std::io::stdin());
    match served.serve_reloading(runner, input, std::io::stdout()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("oap-rust-hub: {err}");
            ExitCode::FAILURE
        }
    }
}

fn relay(
    apply: impl Fn(usize) -> Option<oxap_protocol::EndpointShutdownResponse> + Send + Sync + 'static,
    pending: &Arc<std::sync::atomic::AtomicUsize>,
) {
    let (apply, writing) = (Arc::new(apply), pending.clone());
    let mut count = 0;
    let relayed = ctrlc::set_handler(move || {
        count += 1;
        if count > 2 {
            apply(count);
            return;
        }
        writing.fetch_add(1, Ordering::SeqCst);
        let (applying, written, seen) = (apply.clone(), writing.clone(), count);
        std::thread::spawn(move || {
            if let Some(answer) = applying(seen) {
                eprintln!("{}", signal_line(seen, &answer));
            }
            written.fetch_sub(1, Ordering::SeqCst);
        });
    });
    if let Err(err) = relayed {
        eprintln!("oap-rust-hub: signals are not relayed: {err}");
    }
}

const DEFAULT_ADDR: &str = "127.0.0.1:6270";

fn serve_on(signals: &http::Signals, hub: &Hub, addr: &str) -> Result<(), String> {
    let listener =
        std::net::TcpListener::bind(addr).map_err(|err| format!("listen on {addr}: {err}"))?;
    let bound = listener.local_addr().map_err(|err| err.to_string())?;
    println!("listening on http://{bound}");
    eprintln!(
        "oap-rust-hub: serving adapters: {} (restart kills all sessions)",
        hub.registry().names().join(", ")
    );
    let host = addr.rsplit_once(':').map_or(addr, |(host, _)| host);
    let host_allowlist = match host.trim_start_matches('[').trim_end_matches(']') {
        "localhost" | "127.0.0.1" | "::1" => ["localhost", "127.0.0.1", "::1"]
            .map(str::to_owned)
            .to_vec(),
        _ => Vec::new(),
    };
    http::serve_http_signalled(
        signals,
        listener,
        &HttpOptions {
            host_allowlist,
            ..HttpOptions::default()
        },
    )
    .map_err(|err| err.to_string())
}

fn signal_line(count: usize, answer: &oxap_protocol::EndpointShutdownResponse) -> String {
    let active: Vec<String> = answer
        .active_runs
        .iter()
        .map(|run| format!("{}/{}", run.session_id.as_str(), run.run_id.as_str()))
        .collect();
    let listed = if active.is_empty() {
        "none".to_owned()
    } else {
        active.join(", ")
    };
    if count == 1 {
        format!(
            "oap-rust-hub: shutting down gracefully; still active: {listed}; {} queued run(s) held for the next start; {} lost; signal again to force",
            answer.held.len(),
            answer.lost.len()
        )
    } else {
        format!("oap-rust-hub: forced shutdown; cut off: {listed}")
    }
}
