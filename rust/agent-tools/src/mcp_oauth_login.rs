use std::fmt;
use std::io::Read;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use oxap_auth::{CallbackError, CallbackListener, Pkce, DEFAULT_CALLBACK_WAIT};
use reqwest::blocking::Client;
use reqwest::redirect::Policy;
use serde_json::{json, Map, Value};

use crate::mcp_http::{self, Call};
use crate::mcp_oauth::{self, discover, safe_url};

const LIMIT: u64 = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);
const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"oxap","version":"1"}}}"#;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Discovery(#[from] mcp_oauth::Error),
    #[error(transparent)]
    Mcp(#[from] crate::mcp::Error),
    #[error(transparent)]
    Callback(#[from] CallbackError),
    #[error("the MCP server does not ask for OAuth")]
    NotRequired,
    #[error("the authorization server offers no client registration")]
    RegistrationUnavailable,
    #[error("the authorization server registered a client that must authenticate")]
    UnsupportedClient,
    #[error("the token endpoint issued a token that is not a Bearer token")]
    UnsupportedToken,
    #[error("an OAuth endpoint refused the request")]
    RequestFailed,
    #[error("an OAuth endpoint sent a malformed reply")]
    Response,
    #[error("no secure random source")]
    Random,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub access: String,
    pub refresh: String,
    pub expires: i64,
    pub provider_data: String,
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Login")
            .field("expires", &self.expires)
            .field("provider_data", &self.provider_data)
            .finish_non_exhaustive()
    }
}

pub fn login(endpoint: &str, show_url: &mut dyn FnMut(&str)) -> Result<Login, Error> {
    safe_url(endpoint, true)?;
    let initialize = Call {
        url: endpoint.to_string(),
        body: Some(INITIALIZE.to_string()),
        id: Some(1),
        ..Call::default()
    };
    let reply = mcp_http::call(initialize, Some(TIMEOUT), &|| false)?;
    let challenge = reply.challenge.ok_or(Error::NotRequired)?;
    let metadata = discover(endpoint, &challenge)?;
    let registration_url = metadata
        .registration_endpoint
        .as_deref()
        .ok_or(Error::RegistrationUnavailable)?;
    let listener = CallbackListener::open().map_err(CallbackError::Io)?;
    let redirect = listener.redirect_uri();
    let registration = post(
        registration_url,
        "application/json",
        json!({
            "client_name": "oxap",
            "redirect_uris": [redirect],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        })
        .to_string(),
    )?;
    let client_id = string(&registration, "client_id")?;
    if string(&registration, "token_endpoint_auth_method")? != "none" {
        return Err(Error::UnsupportedClient);
    }
    let pkce = Pkce::generate().map_err(|_| Error::Random)?;
    let mut octets = [0u8; 32];
    getrandom::fill(&mut octets).map_err(|_| Error::Random)?;
    let state = URL_SAFE_NO_PAD.encode(octets);
    let mut query: Vec<(&str, &str)> = vec![
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", redirect.as_str()),
        ("code_challenge", pkce.challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("state", state.as_str()),
        ("resource", metadata.resource.as_str()),
    ];
    if let Some(scope) = &metadata.scope {
        query.push(("scope", scope.as_str()));
    }
    let authorize = &metadata.authorization_endpoint;
    let separator = if authorize.contains('?') { '&' } else { '?' };
    show_url(&format!("{authorize}{separator}{}", form(&query)));
    let code = listener.wait_for_code(&state, &|| false, DEFAULT_CALLBACK_WAIT)?;
    let token = post(
        &metadata.token_endpoint,
        "application/x-www-form-urlencoded",
        form(&[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("redirect_uri", redirect.as_str()),
            ("code", code.as_str()),
            ("code_verifier", pkce.verifier.as_str()),
            ("resource", metadata.resource.as_str()),
        ]),
    )?;
    let access = string(&token, "access_token")?;
    if !string(&token, "token_type")?.eq_ignore_ascii_case("Bearer") {
        return Err(Error::UnsupportedToken);
    }
    let refresh = match token.get("refresh_token") {
        None => "",
        Some(Value::String(value)) => value.as_str(),
        Some(_) => return Err(Error::Response),
    };
    let expires = match token.get("expires_in") {
        None => i64::MAX,
        Some(value) => value
            .as_i64()
            .filter(|seconds| *seconds >= 0)
            .and_then(|seconds| seconds.checked_mul(1000))
            .and_then(|lifetime| now_ms().checked_add(lifetime))
            .ok_or(Error::Response)?,
    };
    let provider_data = json!({
        "issuer": metadata.issuer,
        "client_id": client_id,
        "token_endpoint": metadata.token_endpoint,
        "resource": metadata.resource,
        "scope": metadata.scope,
    });
    Ok(Login {
        access: access.to_string(),
        refresh: refresh.to_string(),
        expires,
        provider_data: provider_data.to_string(),
    })
}

fn post(url: &str, content_type: &str, body: String) -> Result<Map<String, Value>, Error> {
    let client = Client::builder()
        .redirect(Policy::none())
        .timeout(TIMEOUT)
        .build()
        .map_err(|_| Error::RequestFailed)?;
    let response = client
        .post(url)
        .header("Content-Type", content_type)
        .body(body)
        .send()
        .map_err(|_| Error::RequestFailed)?;
    if !response.status().is_success() {
        return Err(Error::RequestFailed);
    }
    let mut reply = Vec::new();
    response
        .take(LIMIT + 1)
        .read_to_end(&mut reply)
        .map_err(|_| Error::RequestFailed)?;
    if reply.len() as u64 > LIMIT {
        return Err(Error::Response);
    }
    match serde_json::from_slice(&reply) {
        Ok(Value::Object(object)) => Ok(object),
        _ => Err(Error::Response),
    }
}

fn string<'a>(object: &'a Map<String, Value>, name: &str) -> Result<&'a str, Error> {
    match object.get(name) {
        Some(Value::String(value)) if !value.is_empty() => Ok(value),
        _ => Err(Error::Response),
    }
}

fn form(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (name, value) in pairs {
        if !out.is_empty() {
            out.push('&');
        }
        out.push_str(name);
        out.push('=');
        for byte in value.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    out.push(char::from(byte))
                }
                _ => out.push_str(&format!("%{byte:02X}")),
            }
        }
    }
    out
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}
