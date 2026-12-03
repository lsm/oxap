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

const FIXTURE: &str = "test-fixture";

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
