use std::fmt;
use std::io;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{Map, Value};

use crate::callback::CallbackError;

const DEFAULT_LIFETIME_SECONDS: i64 = 3600;
pub(crate) const EXPIRY_MARGIN_MS: i64 = 5 * 60 * 1000;

pub trait TokenTransport {
    fn post(&self, url: &str, content_type: &str, body: &str) -> io::Result<(u16, String)>;
}

#[derive(Clone, PartialEq, Eq)]
pub struct OAuthTokens {
    pub access: String,
    pub refresh: String,
    pub expires: i64,
}

impl fmt::Debug for OAuthTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthTokens")
            .field("expires", &self.expires)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LoginError {
    #[error("the sign-in was cancelled")]
    Cancelled,
    #[error("the sign-in was not approved before the deadline")]
    TimedOut,
    #[error("the server does not offer device-code sign-in")]
    DeviceCodeUnavailable,
    #[error(transparent)]
    Callback(#[from] CallbackError),
    #[error("the token endpoint answered HTTP {0}")]
    Status(u16),
    #[error("the token endpoint refused the grant: {0}")]
    Refused(String),
    #[error("the token endpoint reply is not a usable token response")]
    Malformed,
    #[error("the token endpoint could not be reached: {0}")]
    Transport(#[from] io::Error),
    #[error("no secure random source: {0}")]
    Random(getrandom::Error),
}

impl From<getrandom::Error> for LoginError {
    fn from(error: getrandom::Error) -> Self {
        Self::Random(error)
    }
}

pub(crate) fn random_state() -> Result<String, getrandom::Error> {
    let mut octets = [0u8; 32];
    getrandom::fill(&mut octets)?;
    Ok(URL_SAFE_NO_PAD.encode(octets))
}

pub(crate) fn percent_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

pub(crate) const JSON: &str = "application/json";

pub(crate) fn exchange(
    transport: &dyn TokenTransport,
    url: &str,
    body: &Value,
) -> Result<OAuthTokens, LoginError> {
    exchange_reply(transport, url, JSON, &body.to_string()).map(|(tokens, _)| tokens)
}

pub(crate) fn exchange_reply(
    transport: &dyn TokenTransport,
    url: &str,
    content_type: &str,
    body: &str,
) -> Result<(OAuthTokens, Map<String, Value>), LoginError> {
    let (status, reply) = transport.post(url, content_type, body)?;
    let reply = match serde_json::from_str(&reply) {
        Ok(Value::Object(reply)) => reply,
        _ if status != 200 => return Err(LoginError::Status(status)),
        _ => return Err(LoginError::Malformed),
    };
    if let Some(error) = text(&reply, "error") {
        return Err(LoginError::Refused(error.to_owned()));
    }
    if status != 200 {
        return Err(LoginError::Status(status));
    }
    let access = text(&reply, "access_token")
        .or_else(|| text(&reply, "accessToken"))
        .ok_or(LoginError::Malformed)?;
    let refresh = text(&reply, "refresh_token")
        .or_else(|| text(&reply, "refreshToken"))
        .unwrap_or(access);
    let now = now_ms();
    let mut lifetime = seconds(&reply, "expires_in")
        .or_else(|| seconds(&reply, "expiresIn"))
        .unwrap_or(DEFAULT_LIFETIME_SECONDS);
    if lifetime <= 0 {
        lifetime = seconds(&reply, "expires_at")
            .map(|at| at - now / 1000)
            .filter(|left| *left > 0)
            .unwrap_or(DEFAULT_LIFETIME_SECONDS);
    }
    let tokens = OAuthTokens {
        access: access.to_owned(),
        refresh: refresh.to_owned(),
        expires: now + lifetime * 1000 - EXPIRY_MARGIN_MS,
    };
    Ok((tokens, reply))
}

pub(crate) fn text<'a>(reply: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    reply.get(key)?.as_str()
}

pub(crate) fn seconds(reply: &Map<String, Value>, key: &str) -> Option<i64> {
    let value = reply.get(key)?;
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|float| float as i64))
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}
