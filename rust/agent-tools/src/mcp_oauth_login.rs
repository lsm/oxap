use std::time::{Duration, SystemTime, UNIX_EPOCH};

use oxap_auth::{percent_encode, CallbackError, CallbackListener, Pkce, DEFAULT_CALLBACK_WAIT};
use serde_json::{json, Map, Value};

use crate::mcp;
use crate::mcp_http::{self, Call};
use crate::mcp_oauth::{self, discover, exchange, safe_url};

const TIMEOUT: Duration = Duration::from_secs(5);
const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"oxap","version":"1"}}}"#;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Discovery(#[from] mcp_oauth::Error),
    #[error(transparent)]
    Mcp(#[from] mcp::Error),
    #[error("the MCP server does not require OAuth")]
    NotRequired,
    #[error("the authorization server offers no dynamic client registration")]
    RegistrationUnavailable,
    #[error("the OAuth response is malformed")]
    Response,
    #[error("the OAuth server answered with a failing HTTP status")]
    Request,
    #[error(transparent)]
    HttpResponse(#[from] mcp_oauth::ResponseError),
    #[error("the registered OAuth client is not a public client")]
    Client,
    #[error("the OAuth token is not a Bearer token")]
    Token,
    #[error("sign in to the MCP server again")]
    LoginRequired,
    #[error(transparent)]
    Store(#[from] oxap_auth::StoreError),
    #[error(transparent)]
    Save(#[from] oxap_auth::SaveError),
    #[error("saving the credential file failed")]
    SaveFile(#[source] std::io::Error),
    #[error("no secure random bytes are available")]
    Random,
    #[error(transparent)]
    Callback(#[from] CallbackError),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub access: String,
    pub refresh: String,
    pub expires: i64,
    pub issuer: String,
    pub client_id: String,
    pub token_endpoint: String,
    pub resource: String,
    pub scope: Option<String>,
}

fn text<'a>(object: &'a Map<String, Value>, name: &str) -> Result<&'a str, Error> {
    match object.get(name) {
        Some(Value::String(value)) if !value.is_empty() => Ok(value),
        _ => Err(Error::Response),
    }
}

pub(crate) fn post(
    url: &str,
    body: impl FnOnce(reqwest::blocking::RequestBuilder) -> reqwest::blocking::RequestBuilder,
) -> Result<Map<String, Value>, Error> {
    match exchange(
        |client| body(client.post(url)),
        |status| (200..300).contains(&status),
    )? {
        Some(Value::Object(object)) => Ok(object),
        Some(_) => Err(Error::Response),
        None => Err(Error::Request),
    }
}

pub fn login(endpoint: &str, show_url: &mut dyn FnMut(&str)) -> Result<Credentials, Error> {
    safe_url(endpoint, true)?;
    let call = Call {
        url: endpoint.to_string(),
        body: Some(INITIALIZE.to_string()),
        id: Some(1),
        ..Call::default()
    };
    let reply = mcp_http::call(call, Some(TIMEOUT), &|| false)?;
    let challenge = reply.challenge.ok_or(Error::NotRequired)?;
    let metadata = discover(endpoint, &challenge)?;
    let base = &metadata.authorization_endpoint;
    if base.bytes().any(|byte| byte.is_ascii_control()) {
        return Err(mcp_oauth::Error::Url.into());
    }
    let registration_url = metadata
        .registration_endpoint
        .as_deref()
        .ok_or(Error::RegistrationUnavailable)?;
    let listener = CallbackListener::open().map_err(CallbackError::Io)?;
    let redirect = listener.redirect_uri();
    let registration = json!({
        "client_name": "oxap",
        "redirect_uris": [redirect],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let registration = post(registration_url, |request| {
        request
            .header("Content-Type", "application/json")
            .body(registration.to_string())
    })?;
    let client_id = text(&registration, "client_id")?;
    if text(&registration, "token_endpoint_auth_method")? != "none" {
        return Err(Error::Client);
    }
    let pkce = Pkce::generate().map_err(|_| Error::Random)?;
    let state = Pkce::generate().map_err(|_| Error::Random)?.verifier;
    let params = [
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", redirect.as_str()),
        ("code_challenge", &pkce.challenge),
        ("code_challenge_method", "S256"),
        ("state", &state),
        ("resource", &metadata.resource),
    ];
    let query = params
        .into_iter()
        .chain(metadata.scope.as_deref().map(|scope| ("scope", scope)))
        .map(|(name, value)| format!("{name}={}", percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    let separator = if base.contains('?') { '&' } else { '?' };
    show_url(&format!("{base}{separator}{query}"));
    let code = listener.wait_for_code(&state, &|| false, DEFAULT_CALLBACK_WAIT)?;
    let token = post(&metadata.token_endpoint, |request| {
        request.form(&[
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("redirect_uri", &redirect),
            ("code", &code),
            ("code_verifier", &pkce.verifier),
            ("resource", &metadata.resource),
        ])
    })?;
    let (access, refresh, expires) = token_values(&token)?;
    Ok(Credentials {
        access: access.to_string(),
        refresh: refresh.unwrap_or_default().to_string(),
        expires,
        issuer: metadata.issuer,
        client_id: client_id.to_string(),
        token_endpoint: metadata.token_endpoint,
        resource: metadata.resource,
        scope: metadata.scope,
    })
}

pub(crate) fn now() -> Result<i64, Error> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Response)?
        .as_millis() as i64)
}

pub(crate) fn bearer(access: &str) -> Result<(), Error> {
    let unpadded = access.trim_end_matches('=');
    if unpadded.is_empty()
        || !unpadded
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~+/".contains(&byte))
    {
        return Err(Error::Token);
    }
    Ok(())
}

pub(crate) fn token_values(token: &Map<String, Value>) -> Result<(&str, Option<&str>, i64), Error> {
    let access = text(token, "access_token")?;
    if !text(token, "token_type")?.eq_ignore_ascii_case("Bearer") {
        return Err(Error::Token);
    }
    bearer(access)?;
    let refresh = match token.get("refresh_token") {
        None => None,
        Some(Value::String(refresh)) => Some(refresh.as_str()),
        Some(_) => return Err(Error::Response),
    };
    let expires = match token.get("expires_in") {
        None => i64::MAX,
        Some(seconds) => {
            let now = now()?;
            seconds
                .as_i64()
                .filter(|seconds| *seconds >= 0)
                .and_then(|seconds| seconds.checked_mul(1000))
                .and_then(|millis| millis.checked_add(now))
                .ok_or(Error::Response)?
        }
    };
    Ok((access, refresh, expires))
}
