use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Map, Value};

use crate::callback::{CallbackError, CallbackListener};
use crate::oauth::{
    exchange_reply, percent_encode, random_state, text, LoginError, TokenTransport, JSON,
};
use crate::pkce::Pkce;
use crate::store::ProviderAuth;

pub const CALLBACK_PORT: u16 = 1455;

const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const AUTHORIZE_URL: &str = "https://auth.openai.com/oauth/authorize";
const TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
const CALLBACK_PATH: &str = "/auth/callback";
const SCOPES: &str =
    "openid profile email offline_access api.connectors.read api.connectors.invoke";
const ORIGINATOR: &str = "codex_cli_rs";
const FORM: &str = "application/x-www-form-urlencoded";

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
    let body = form(&[
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", &redirect),
        ("client_id", CLIENT_ID),
        ("code_verifier", &pkce.verifier),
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
        let payload = text(reply, "id_token")?.split('.').nth(1)?;
        let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
        find_account(&claims).map(str::to_owned)
    })?;
    Some(json!({"source": "openai-codex", "account_id": account}).to_string())
}

fn account_id(object: &Map<String, Value>) -> Option<&str> {
    text(object, "account_id").filter(|id| !id.is_empty())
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
