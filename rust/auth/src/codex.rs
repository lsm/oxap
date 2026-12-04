use std::thread;
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Map, Value};

use crate::callback::{CallbackError, CallbackListener};
use crate::oauth::{
    exchange_reply, percent_encode, random_state, text, LoginError, TokenTransport, JSON,
};
use crate::pkce::Pkce;
use crate::store::ProviderAuth;

mod cli_import;

pub use cli_import::{client_version, import_cli};

pub const CALLBACK_PORT: u16 = 1455;

const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const AUTHORIZE_URL: &str = "https://auth.openai.com/oauth/authorize";
const TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
const CALLBACK_PATH: &str = "/auth/callback";
const SCOPES: &str =
    "openid profile email offline_access api.connectors.read api.connectors.invoke";
const ORIGINATOR: &str = "codex_cli_rs";
const FORM: &str = "application/x-www-form-urlencoded";
const USER_CODE_URL: &str = "https://auth.openai.com/api/accounts/deviceauth/usercode";
const DEVICE_TOKEN_URL: &str = "https://auth.openai.com/api/accounts/deviceauth/token";
const DEVICE_VERIFICATION_URL: &str = "https://auth.openai.com/codex/device";
const DEVICE_REDIRECT_URI: &str = "https://auth.openai.com/deviceauth/callback";
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(5);
const CANCEL_CHECK: Duration = Duration::from_millis(100);

pub fn login_loopback(
    transport: &dyn TokenTransport,
    port: u16,
    show: impl FnOnce(&str),
    cancelled: &dyn Fn() -> bool,
    wait: Duration,
) -> Result<ProviderAuth, LoginError> {
    let listener = CallbackListener::open_at(port, CALLBACK_PATH).map_err(CallbackError::Io)?;
    let redirect = listener.redirect_uri();
    let pkce = Pkce::generate()?;
    let state = random_state()?;
    show(&authorize_url(&redirect, &pkce.challenge, &state));
    let code = listener.wait_for_code(&state, cancelled, wait)?;
    exchange_code(transport, &code, &redirect, &pkce.verifier)
}

pub fn login_device(
    transport: &dyn TokenTransport,
    show: impl FnOnce(&str, &str),
    cancelled: &dyn Fn() -> bool,
    wait: Duration,
) -> Result<ProviderAuth, LoginError> {
    login_browser_or_device(transport, None, show, cancelled, wait)
}

pub fn login_browser_or_device(
    transport: &dyn TokenTransport,
    browser_port: Option<u16>,
    show: impl FnOnce(&str, &str),
    cancelled: &dyn Fn() -> bool,
    wait: Duration,
) -> Result<ProviderAuth, LoginError> {
    let listener =
        browser_port.and_then(|port| CallbackListener::open_at(port, CALLBACK_PATH).ok());
    let mut device = match request_user_code(transport) {
        Ok(device) => Some(device),
        Err(_) if listener.is_some() => None,
        Err(error) => return Err(error),
    };
    let deadline = Instant::now() + wait;
    let pkce = Pkce::generate()?;
    let state = random_state()?;
    let redirect = listener.as_ref().map(CallbackListener::redirect_uri);
    let instructions = match (&device, &redirect) {
        (Some(device), Some(_)) => format!("Open this URL in a browser on this computer. On another device, open {DEVICE_VERIFICATION_URL} and enter code {} instead.", device.user_code),
        (Some(device), None) => format!("Enter code: {}", device.user_code),
        (None, _) => "Open this URL in a browser on this computer; the login finishes on its own.".to_owned(),
    };
    let url = redirect
        .as_deref()
        .map_or(DEVICE_VERIFICATION_URL.to_owned(), |redirect| {
            authorize_url(redirect, &pkce.challenge, &state)
        });
    show(&url, &instructions);
    let mut next_poll = Instant::now();
    loop {
        if cancelled() {
            return Err(LoginError::Cancelled);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(LoginError::TimedOut);
        }
        if let (Some(listener), Some(redirect)) = (&listener, &redirect) {
            if let Some(code) = listener.take(&state, cancelled)? {
                return exchange_code(transport, &code, redirect, &pkce.verifier);
            }
        } else if now < next_poll {
            thread::sleep(CANCEL_CHECK.min(next_poll.min(deadline) - now));
            continue;
        }
        let Some(held) = &device else { continue };
        if Instant::now() < next_poll {
            continue;
        }
        let poll = json!({"device_auth_id": held.id, "user_code": held.user_code}).to_string();
        let (status, reply) = transport.post(DEVICE_TOKEN_URL, JSON, &poll)?;
        match status {
            200 => {
                let reply = object(&reply).ok_or(LoginError::Malformed)?;
                let code = filled(&reply, "authorization_code").ok_or(LoginError::Malformed)?;
                let verifier = filled(&reply, "code_verifier").ok_or(LoginError::Malformed)?;
                return exchange_code(transport, code, DEVICE_REDIRECT_URI, verifier);
            }
            403 | 404 => next_poll = Instant::now() + held.interval,
            _ if listener.is_some() => device = None,
            _ => return Err(LoginError::Status(status)),
        }
    }
}

pub fn refresh(
    transport: &dyn TokenTransport,
    refresh_token: &str,
    provider_data_before: Option<&str>,
) -> Result<ProviderAuth, LoginError> {
    let body = json!({
        "client_id": CLIENT_ID,
        "grant_type": "refresh_token",
        "refresh_token": refresh_token,
    });
    let (tokens, reply) = exchange_reply(transport, TOKEN_URL, JSON, &body.to_string())?;
    Ok(ProviderAuth::OAuth {
        refresh: text(&reply, "refresh_token")
            .unwrap_or(refresh_token)
            .to_owned(),
        access: tokens.access,
        expires: tokens.expires,
        provider_data: provider_data(&reply).or_else(|| provider_data_before.map(str::to_owned)),
    })
}

struct DeviceCode {
    id: String,
    user_code: String,
    interval: Duration,
}

fn request_user_code(transport: &dyn TokenTransport) -> Result<DeviceCode, LoginError> {
    let body = json!({"client_id": CLIENT_ID}).to_string();
    let (status, reply) = transport.post(USER_CODE_URL, JSON, &body)?;
    match status {
        200 => {}
        404 => return Err(LoginError::DeviceCodeUnavailable),
        _ => return Err(LoginError::Status(status)),
    }
    let reply = object(&reply).ok_or(LoginError::Malformed)?;
    let id = filled(&reply, "device_auth_id").ok_or(LoginError::Malformed)?;
    let user_code = filled(&reply, "user_code")
        .or_else(|| filled(&reply, "usercode"))
        .ok_or(LoginError::Malformed)?;
    let interval = match reply.get("interval") {
        None => DEFAULT_POLL_INTERVAL,
        Some(Value::Number(seconds)) => {
            Duration::from_secs(seconds.as_u64().ok_or(LoginError::Malformed)?)
        }
        Some(Value::String(seconds)) => {
            Duration::from_secs(seconds.trim().parse().map_err(|_| LoginError::Malformed)?)
        }
        Some(_) => return Err(LoginError::Malformed),
    };
    Ok(DeviceCode {
        id: id.to_owned(),
        user_code: user_code.to_owned(),
        interval,
    })
}

fn exchange_code(
    transport: &dyn TokenTransport,
    code: &str,
    redirect: &str,
    verifier: &str,
) -> Result<ProviderAuth, LoginError> {
    let body = form(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect),
        ("client_id", CLIENT_ID),
        ("code_verifier", verifier),
    ]);
    let (tokens, reply) = exchange_reply(transport, TOKEN_URL, FORM, &body)?;
    let refresh = text(&reply, "refresh_token").ok_or(LoginError::Malformed)?;
    Ok(ProviderAuth::OAuth {
        refresh: refresh.to_owned(),
        access: tokens.access,
        expires: tokens.expires,
        provider_data: provider_data(&reply),
    })
}

fn object(reply: &str) -> Option<Map<String, Value>> {
    match serde_json::from_str(reply) {
        Ok(Value::Object(object)) => Some(object),
        _ => None,
    }
}

fn filled<'a>(reply: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    text(reply, key).filter(|value| !value.is_empty())
}

fn authorize_url(redirect: &str, challenge: &str, state: &str) -> String {
    let query = form(&[
        ("response_type", "code"),
        ("client_id", CLIENT_ID),
        ("redirect_uri", redirect),
        ("scope", SCOPES),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("id_token_add_organizations", "true"),
        ("codex_cli_simplified_flow", "true"),
        ("state", state),
        ("originator", ORIGINATOR),
    ]);
    format!("{AUTHORIZE_URL}?{query}")
}

fn form(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(key, value)| format!("{key}={}", percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn provider_data(reply: &Map<String, Value>) -> Option<String> {
    let account = account_id(reply).map(str::to_owned).or_else(|| {
        let claims = jwt_claims(text(reply, "id_token")?)?;
        find_account(&claims).map(str::to_owned)
    })?;
    Some(json!({"source": "openai-codex", "account_id": account}).to_string())
}

fn jwt_claims(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()
}

fn account_id(object: &Map<String, Value>) -> Option<&str> {
    text(object, "account_id").filter(|id| !id.is_empty())
}

pub fn stored_account_id(auth: &ProviderAuth) -> Option<String> {
    let ProviderAuth::OAuth {
        provider_data: Some(data),
        ..
    } = auth
    else {
        return None;
    };
    let data: Value = serde_json::from_str(data).ok()?;
    account_id(data.as_object()?).map(str::to_owned)
}

fn find_account(value: &Value) -> Option<&str> {
    match value {
        Value::Object(object) => {
            account_id(object).or_else(|| object.values().find_map(find_account))
        }
        Value::Array(items) => items.iter().find_map(find_account),
        _ => None,
    }
}
