use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use oxap_auth::{
    anthropic, codex, copilot, keychain_service, AuthStore, HttpTransport, LoginError,
    ProviderAuth, SystemKeychain, DEFAULT_CALLBACK_WAIT,
};
use oxap_provider_catalog::Catalog;
use serde::Serialize;
use serde_json::{json, Value};

pub const USAGE: &str = "oap-rust-hub auth login --provider ID [--json] signs in to a provider and stores its credential";
pub const PROVIDERS_USAGE: &str = "oap-rust-hub auth providers [--json] lists providers";
pub const MCP_LOGIN_USAGE: &str = "oap-rust-hub auth mcp-login --endpoint <url>";
pub const MCP_STATUS_USAGE: &str = "oap-rust-hub auth mcp-status --endpoint <url>";

const FIXTURE: &str = "test-fixture";

pub fn run_mcp_login(args: &[String]) -> ExitCode {
    run_mcp_command(args, MCP_LOGIN_USAGE, |endpoint| {
        mcp_login(endpoint).map(|()| "authenticated")
    })
}

pub fn run_mcp_status(args: &[String]) -> ExitCode {
    run_mcp_command(args, MCP_STATUS_USAGE, mcp_status)
}

fn run_mcp_command(
    args: &[String],
    usage: &str,
    command: impl FnOnce(&str) -> Result<&'static str, &'static str>,
) -> ExitCode {
    let endpoint = match args {
        [flag, endpoint] if flag == "--endpoint" => endpoint,
        _ => {
            eprintln!("Usage: {usage}\nerror: InvalidArgument");
            return ExitCode::FAILURE;
        }
    };
    match command(endpoint) {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(code) => {
            eprintln!("error: {code}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(unix))]
fn mcp_status(_: &str) -> Result<&'static str, &'static str> {
    Err("UnsupportedPlatform")
}

#[cfg(unix)]
fn mcp_status(endpoint: &str) -> Result<&'static str, &'static str> {
    oxap_tools::mcp_oauth::safe_url(endpoint, true).map_err(|_| "InvalidOAuthUrl")?;
    let home = std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .ok_or("NoHomeDir")?;
    let store = AuthStore::load_default(Path::new(&home), &SystemKeychain, &keychain_service())
        .map_err(|error| match error {
            oxap_auth::StoreError::Read { .. } => "AuthLoginFailed",
            _ => "SyntaxError",
        })?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "AuthLoginFailed")?
        .as_millis();
    let now = i64::try_from(now).map_err(|_| "AuthLoginFailed")?;
    stored_mcp_status(
        store.providers.get(&format!("mcp:{endpoint}")),
        endpoint,
        now,
    )
}

#[cfg(unix)]
#[derive(serde::Deserialize)]
struct McpStatusRegistration {
    client_id: String,
    issuer: String,
    token_endpoint: String,
    resource: String,
}

#[cfg(unix)]
fn stored_mcp_status(
    auth: Option<&ProviderAuth>,
    endpoint: &str,
    now: i64,
) -> Result<&'static str, &'static str> {
    let Some(ProviderAuth::OAuth {
        access,
        refresh,
        expires,
        provider_data: Some(data),
    }) = auth
    else {
        return Err("AuthLoginFailed");
    };
    let registration: McpStatusRegistration = serde_json::from_str(data).map_err(|error| {
        if error.is_eof() {
            "UnexpectedEndOfInput"
        } else if error.is_syntax() {
            "SyntaxError"
        } else if error.to_string().starts_with("duplicate field ") {
            "DuplicateField"
        } else {
            "InvalidOAuthResponse"
        }
    })?;
    if !data.trim_start().starts_with('{')
        || registration.client_id.is_empty()
        || registration.issuer.is_empty()
        || registration.token_endpoint.is_empty()
        || registration.resource != endpoint
    {
        return Err("InvalidOAuthResponse");
    }
    if access.is_empty() || *expires <= now {
        return Err("AuthLoginFailed");
    }
    Ok(if refresh.is_empty() {
        "authenticated"
    } else {
        "authenticated (refreshable)"
    })
}

#[cfg(not(unix))]
fn mcp_login(_: &str) -> Result<(), &'static str> {
    Err("UnsupportedPlatform")
}

#[cfg(unix)]
fn mcp_login(endpoint: &str) -> Result<(), &'static str> {
    let home = std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .ok_or("CredentialNotSaved")?;
    let store = oxap_tools::mcp_oauth_credentials::CredentialStore {
        home: Path::new(&home),
        keychain: &SystemKeychain,
        service: &keychain_service(),
    };
    store
        .login(endpoint, &mut |url| println!("{url}"))
        .map_err(mcp_login_error)
}

#[cfg(unix)]
fn mcp_login_error(error: oxap_tools::mcp_oauth_login::Error) -> &'static str {
    use oxap_auth::CallbackError;
    use oxap_tools::{mcp, mcp_oauth, mcp_oauth_login::Error};

    match error {
        Error::Discovery(error) => match error {
            mcp_oauth::Error::Url => "InvalidOAuthUrl",
            mcp_oauth::Error::Challenge => "InvalidOAuthChallenge",
            mcp_oauth::Error::Metadata => "InvalidOAuthMetadata",
            mcp_oauth::Error::Response(error) => error.code(),
            mcp_oauth::Error::Resource => "InvalidOAuthResource",
            mcp_oauth::Error::Issuer => "InvalidOAuthIssuer",
            mcp_oauth::Error::Pkce => "UnsupportedOAuthPkce",
        },
        Error::Mcp(mcp::Error::HttpFailure) => "McpHttpFailure",
        Error::Mcp(mcp::Error::InvalidResponse) => "InvalidMcpResponse",
        Error::Mcp(mcp::Error::Closed) => "McpServerClosed",
        Error::Mcp(mcp::Error::Timeout) => "Timeout",
        Error::Mcp(mcp::Error::Cancelled) => "Cancelled",
        Error::Mcp(mcp::Error::Io(error)) => mcp_login_io_error(&error),
        Error::NotRequired => "OAuthNotRequired",
        Error::RegistrationUnavailable => "OAuthRegistrationUnavailable",
        Error::Response => "InvalidOAuthResponse",
        Error::Request => "OAuthRequestFailed",
        Error::HttpResponse(error) => error.code(),
        Error::Client => "UnsupportedOAuthClient",
        Error::Token => "UnsupportedOAuthToken",
        Error::Store(_) | Error::Save(_) | Error::SaveFile(_) => "CredentialNotSaved",
        Error::Callback(CallbackError::TimedOut) => "LoginTimedOut",
        Error::Callback(CallbackError::Cancelled) => "AuthFlowCancelled",
        _ => "OAuthFailed",
    }
}

#[cfg(unix)]
fn mcp_login_io_error(error: &io::Error) -> &'static str {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(error) = source {
        if let Some(error) = error.downcast_ref::<io::Error>() {
            match error.kind() {
                io::ErrorKind::ConnectionRefused => return "ConnectionRefused",
                io::ErrorKind::ConnectionReset => return "ConnectionReset",
                io::ErrorKind::TimedOut => return "Timeout",
                _ => {}
            }
        }
        source = error.source();
    }
    "OAuthFailed"
}

fn fixture_requested() -> bool {
    std::env::var("OXAP_TEST_FIXTURE_PROVIDER")
        .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
}

#[derive(Serialize)]
struct ListedProvider<'a> {
    id: &'a str,
    name: &'a str,
}

#[derive(Serialize)]
struct ProviderListing<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    providers: Vec<ListedProvider<'a>>,
}

pub fn run_providers(args: &[String]) -> ExitCode {
    let json = match args {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => {
            eprintln!("usage: {PROVIDERS_USAGE}");
            return ExitCode::from(2);
        }
    };
    match write_providers(&mut io::stdout().lock(), json) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("auth providers failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn write_providers(out: &mut impl Write, json: bool) -> io::Result<()> {
    let mut providers: Vec<_> = Catalog::embedded()
        .providers
        .iter()
        .map(|provider| ListedProvider {
            id: &provider.id,
            name: if provider.display_name.is_empty() {
                &provider.id
            } else {
                &provider.display_name
            },
        })
        .collect();
    if fixture_requested() {
        providers.push(ListedProvider {
            id: FIXTURE,
            name: "Test Fixture (CI)",
        });
    }
    if json {
        let listing = ProviderListing {
            kind: "providers",
            providers,
        };
        writeln!(out, "{}", serde_json::to_string(&listing)?)?;
    } else {
        for provider in providers {
            writeln!(out, "{}", provider.id)?;
        }
    }
    out.flush()
}

enum Failure {
    Cancelled,
    Failed(String, String),
}

impl From<LoginError> for Failure {
    fn from(error: LoginError) -> Self {
        match error {
            LoginError::Cancelled => Self::Cancelled,
            error => {
                let name = format!("{error:?}");
                let code = name.split(['(', ' ']).next().unwrap_or_default();
                Self::Failed(code.to_owned(), "auth login failed".to_owned())
            }
        }
    }
}

struct Login {
    provider: String,
    json: bool,
}

pub fn run(args: &[String]) -> ExitCode {
    let mut provider = None;
    let mut json = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.as_slice().first()) {
            ("--json", _) => json = true,
            ("--provider", Some(_)) => provider = args.next().cloned(),
            _ => return usage(),
        }
    }
    let Some(provider) = provider else {
        return usage();
    };
    let login = Login { provider, json };
    login.say(
        "progress",
        json!({"message": "Auth flow started."}),
        "Auth flow started.\n",
    );
    let home = std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| Failure::Failed("CredentialNotSaved".into(), "HOME is not set".into()));
    let result = home.and_then(|home| login.save(&home, login.provider_auth()?));
    let (code, message) = match result {
        Ok(()) => {
            login.say("success", json!({}), "Login successful.\n");
            return ExitCode::SUCCESS;
        }
        Err(Failure::Cancelled) => ("cancelled".to_owned(), "auth flow cancelled".to_owned()),
        Err(Failure::Failed(code, message)) => (code, message),
    };
    if login.json {
        login.say("error", json!({"code": code, "message": message}), "");
    } else if code == "cancelled" {
        eprintln!("auth login cancelled");
    } else if message == "auth login failed" {
        eprintln!("auth login failed: {code}");
    } else {
        eprintln!("auth login failed: {code}: {message}");
    }
    ExitCode::FAILURE
}

fn usage() -> ExitCode {
    eprintln!("usage: {USAGE}");
    ExitCode::from(2)
}

impl Login {
    fn say(&self, kind: &str, fields: Value, text: &str) {
        let mut out = io::stdout().lock();
        if self.json {
            let mut line = json!({"type": kind, "provider": self.provider});
            if let (Value::Object(line), Value::Object(fields)) = (&mut line, fields) {
                line.extend(fields);
            }
            let _ = writeln!(out, "{line}");
        } else {
            let _ = out.write_all(text.as_bytes());
        }
        let _ = out.flush();
    }

    fn show(&self, url: &str, instructions: &str) {
        let text = match instructions {
            "" => format!("{url}\n"),
            _ => format!("{url}\n{instructions}\n"),
        };
        let instructions = Some(instructions).filter(|text| !text.is_empty());
        self.say(
            "auth_url",
            json!({"url": url, "instructions": instructions}),
            &text,
        );
    }

    fn ask(&self, message: &str, allow_empty: bool) -> Option<String> {
        loop {
            self.say(
                "prompt",
                json!({"message": message, "allow_empty": allow_empty}),
                &format!("{message} "),
            );
            let mut answer = String::new();
            if matches!(io::stdin().lock().read_line(&mut answer), Ok(0) | Err(_)) {
                return None;
            }
            let answer = answer.trim_end_matches(['\r', '\n']);
            if allow_empty || !answer.is_empty() {
                return Some(answer.to_owned());
            }
        }
    }

    fn provider_auth(&self) -> Result<ProviderAuth, Failure> {
        let transport =
            || HttpTransport::new().map_err(|error| Failure::from(LoginError::from(error)));
        let never = || false;
        Ok(match self.provider.as_str() {
            FIXTURE if fixture_requested() => self.fixture()?,
            "anthropic" => {
                let tokens = anthropic::login_pasted(&transport()?, |url| {
                    self.show(url, "Paste the code from the URL after '#code=' below:");
                    self.ask("Enter code:", false).unwrap_or_default()
                })?;
                ProviderAuth::OAuth {
                    refresh: tokens.refresh,
                    access: tokens.access,
                    expires: tokens.expires,
                    provider_data: None,
                }
            }
            "github-copilot" => {
                let domain = self
                    .ask("GitHub domain (press Enter for github.com):", true)
                    .ok_or(Failure::Cancelled)?;
                copilot::login_device(
                    &transport()?,
                    &domain,
                    |url, text| self.show(url, text),
                    &never,
                )?
            }
            "openai-codex" => codex::login_browser_or_device(
                &transport()?,
                Some(codex::CALLBACK_PORT),
                |url, text| self.show(url, text),
                &never,
                DEFAULT_CALLBACK_WAIT,
            )?,
            _ => {
                return Err(Failure::Failed(
                    "UnknownProvider".into(),
                    "auth login failed".into(),
                ))
            }
        })
    }

    fn fixture(&self) -> Result<ProviderAuth, Failure> {
        self.show(
            "https://example.invalid/makai-test-fixture-login",
            "Enter code 'ok' to complete fixture login.",
        );
        while self
            .ask("Enter fixture code:", false)
            .ok_or(Failure::Cancelled)?
            != "ok"
        {
            let retry = "Invalid fixture code, try again.";
            self.say("progress", json!({"message": retry}), &format!("{retry}\n"));
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Ok(ProviderAuth::OAuth {
            refresh: "fixture-refresh-token".into(),
            access: "fixture-access-token".into(),
            expires: i64::try_from(now.as_millis()).unwrap_or(i64::MAX) + 3_600_000,
            provider_data: Some(r#"{"provider":"test-fixture"}"#.into()),
        })
    }

    fn save(&self, home: &Path, auth: ProviderAuth) -> Result<(), Failure> {
        let failed = |error: String| Failure::Failed("CredentialNotSaved".into(), error);
        let key = Catalog::embedded()
            .credential_key(&self.provider)
            .to_owned();
        if cfg!(target_os = "macos") {
            AuthStore::save_provider(home, &SystemKeychain, &keychain_service(), &key, auth)
                .map_err(|error| failed(error.to_string()))
        } else {
            let mut store =
                AuthStore::load_file(home).map_err(|error| failed(error.to_string()))?;
            store.providers.insert(key, auth);
            store
                .save_file(home)
                .map_err(|error| failed(error.to_string()))
        }
    }
}
