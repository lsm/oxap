use std::io::Read;
use std::time::Duration;

use reqwest::blocking::{Client, RequestBuilder};
use reqwest::redirect::Policy;
use reqwest::Url;
use serde_json::{Map, Value};

const LIMIT: u64 = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);
const TOKEN: &str = "!#$%&'*+-.^_`|~";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the OAuth URL is not an https URL or a permitted loopback one")]
    Url,
    #[error("the WWW-Authenticate challenge is not a usable Bearer challenge")]
    Challenge,
    #[error("the OAuth metadata is malformed or has a failing HTTP status")]
    Metadata,
    #[error(transparent)]
    Response(#[from] ResponseError),
    #[error("the protected resource metadata names another resource")]
    Resource,
    #[error("the authorization server metadata names another issuer")]
    Issuer,
    #[error("the authorization server does not support S256 PKCE")]
    Pkce,
}

#[derive(Debug, thiserror::Error)]
pub enum ResponseError {
    #[error("the OAuth HTTP request failed")]
    Request,
    #[error("the OAuth HTTP request timed out")]
    Timeout,
    #[error("the OAuth response is not valid JSON")]
    Syntax,
    #[error("the OAuth response contains incomplete JSON")]
    Incomplete,
    #[error("the OAuth response contains a duplicate JSON field")]
    DuplicateField,
}

impl ResponseError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Request => "RequestFailed",
            Self::Timeout => "Timeout",
            Self::Syntax => "SyntaxError",
            Self::Incomplete => "UnexpectedEndOfInput",
            Self::DuplicateField => "DuplicateField",
        }
    }
}

impl From<reqwest::Error> for ResponseError {
    fn from(error: reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::Timeout
        } else {
            Self::Request
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    pub resource: String,
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: Option<String>,
    pub scope: Option<String>,
}

pub fn safe_url(value: &str, allow_loopback: bool) -> Result<Url, Error> {
    let url = Url::parse(value).map_err(|_| Error::Url)?;
    let host = url.host_str().unwrap_or("");
    if host.is_empty()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(Error::Url);
    }
    let loopback = is_loopback(&url);
    if loopback && !allow_loopback {
        return Err(Error::Url);
    }
    if url.scheme() != "https" && !(loopback && url.scheme() == "http") {
        return Err(Error::Url);
    }
    Ok(url)
}

pub fn is_loopback(url: &Url) -> bool {
    matches!(
        url.host_str(),
        Some(host) if host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]"
    )
}

fn challenge_param<'a>(challenge: &'a str, name: &str) -> Result<Option<&'a str>, Error> {
    let rest = challenge
        .get(..7)
        .filter(|prefix| prefix.eq_ignore_ascii_case("Bearer "))
        .map(|_| &challenge[7..])
        .ok_or(Error::Challenge)?;
    let bytes = rest.as_bytes();
    let mut parts = Vec::new();
    let (mut start, mut index, mut quoted) = (0, 0, false);
    while index < bytes.len() {
        match bytes[index] {
            b'\\' if quoted => index += 1,
            b'"' => quoted = !quoted,
            b',' if !quoted => {
                parts.push(&rest[start..index]);
                start = index + 1;
            }
            _ => {}
        }
        index += 1;
    }
    if quoted || index > bytes.len() {
        return Err(Error::Challenge);
    }
    parts.push(&rest[start..]);
    for part in parts {
        let Some((key, value)) = part.trim_matches([' ', '\t']).split_once('=') else {
            continue;
        };
        if !key.trim_matches([' ', '\t']).eq_ignore_ascii_case(name) {
            continue;
        }
        let value = value.trim_matches([' ', '\t']);
        if !value.is_empty() && !value.starts_with('"') {
            if !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || TOKEN.as_bytes().contains(&byte))
            {
                return Err(Error::Challenge);
            }
            return Ok(Some(value));
        }
        let inner = value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .filter(|inner| !inner.is_empty() && !inner.contains(['\\', '"']))
            .ok_or(Error::Challenge)?;
        return Ok(Some(inner));
    }
    Ok(None)
}

fn text<'a>(object: &'a Map<String, Value>, name: &str) -> Result<&'a str, Error> {
    match object.get(name) {
        Some(Value::String(value)) if !value.is_empty() => Ok(value),
        _ => Err(Error::Metadata),
    }
}

fn fetch(url: &str) -> Result<Map<String, Value>, Error> {
    match exchange(|client| client.get(url), |status| status == 200)? {
        Some(Value::Object(object)) => Ok(object),
        _ => Err(Error::Metadata),
    }
}

pub(crate) fn exchange(
    request: impl FnOnce(&Client) -> RequestBuilder,
    accept: impl Fn(u16) -> bool,
) -> Result<Option<Value>, ResponseError> {
    let client = Client::builder()
        .redirect(Policy::none())
        .timeout(TIMEOUT)
        .build()?;
    let response = request(&client).send()?;
    let status = response.status().as_u16();
    let mut body = Vec::new();
    response
        .take(LIMIT + 1)
        .read_to_end(&mut body)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::TimedOut
                || error
                    .get_ref()
                    .and_then(|source| source.downcast_ref::<reqwest::Error>())
                    .is_some_and(reqwest::Error::is_timeout)
            {
                ResponseError::Timeout
            } else {
                ResponseError::Request
            }
        })?;
    if body.len() as u64 > LIMIT {
        return Err(ResponseError::Request);
    }
    if !accept(status) {
        return Ok(None);
    }
    parse_json(&body).map(Some)
}

fn parse_json(body: &[u8]) -> Result<Value, ResponseError> {
    let raw = std::str::from_utf8(body).map_err(|_| ResponseError::Syntax)?;
    let value = serde_json::from_str(raw).map_err(|error| {
        if error.is_eof() {
            ResponseError::Incomplete
        } else {
            ResponseError::Syntax
        }
    })?;
    if oxap_validation::duplicate_key(raw).is_some() {
        return Err(ResponseError::DuplicateField);
    }
    Ok(value)
}

pub fn discover(endpoint: &str, challenge: &str) -> Result<Metadata, Error> {
    let loopback = is_loopback(&safe_url(endpoint, true)?);
    let metadata_url = challenge_param(challenge, "resource_metadata")?.ok_or(Error::Challenge)?;
    safe_url(metadata_url, loopback)?;
    let resource_doc = fetch(metadata_url)?;
    let resource = text(&resource_doc, "resource")?;
    safe_url(resource, loopback)?;
    if resource != endpoint {
        return Err(Error::Resource);
    }
    let scope = match (
        challenge_param(challenge, "scope")?,
        resource_doc.get("scopes_supported"),
    ) {
        (Some(scope), _) => Some(scope.to_string()),
        (None, Some(Value::Array(items))) => {
            let scopes = items
                .iter()
                .map(|item| match item {
                    Value::String(value) if !value.is_empty() && !value.contains(' ') => {
                        Ok(value.as_str())
                    }
                    _ => Err(Error::Metadata),
                })
                .collect::<Result<Vec<_>, _>>()?;
            Some(scopes.join(" ")).filter(|scope| !scope.is_empty())
        }
        (None, Some(_)) => return Err(Error::Metadata),
        (None, None) => None,
    };
    let issuer = match resource_doc.get("authorization_servers") {
        Some(Value::Array(servers)) => match servers.first() {
            Some(Value::String(issuer)) => issuer.as_str(),
            _ => return Err(Error::Metadata),
        },
        _ => return Err(Error::Metadata),
    };
    if safe_url(issuer, loopback)?.query().is_some() {
        return Err(Error::Url);
    }
    let authority = issuer.find("://").ok_or(Error::Url)? + 3;
    let split = issuer[authority..]
        .find('/')
        .map_or(issuer.len(), |at| authority + at);
    let server_doc = fetch(&format!(
        "{}/.well-known/oauth-authorization-server{}",
        &issuer[..split],
        &issuer[split..]
    ))?;
    if text(&server_doc, "issuer")? != issuer {
        return Err(Error::Issuer);
    }
    if let Some(methods) = server_doc.get("code_challenge_methods_supported") {
        let Value::Array(methods) = methods else {
            return Err(Error::Metadata);
        };
        if methods.iter().any(|method| !method.is_string()) {
            return Err(Error::Metadata);
        }
        if !methods.iter().any(|method| method == "S256") {
            return Err(Error::Pkce);
        }
    }
    let authorization_endpoint = text(&server_doc, "authorization_endpoint")?;
    let token_endpoint = text(&server_doc, "token_endpoint")?;
    safe_url(authorization_endpoint, loopback)?;
    safe_url(token_endpoint, loopback)?;
    let registration_endpoint = match server_doc.get("registration_endpoint") {
        None => None,
        Some(_) => {
            let value = text(&server_doc, "registration_endpoint")?;
            safe_url(value, loopback)?;
            Some(value.to_string())
        }
    };
    Ok(Metadata {
        resource: resource.to_string(),
        issuer: issuer.to_string(),
        authorization_endpoint: authorization_endpoint.to_string(),
        token_endpoint: token_endpoint.to_string(),
        registration_endpoint,
        scope,
    })
}
