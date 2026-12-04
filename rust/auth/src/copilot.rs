use std::io;
use std::thread;
use std::time::{Duration, Instant};

use reqwest::Url;
use serde_json::{json, Map, Value};

use crate::oauth::{now_ms, percent_encode, text, LoginError};
use crate::store::ProviderAuth;

pub trait CopilotTransport {
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &str) -> io::Result<(u16, String)>;
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> io::Result<(u16, String)>;
}

const CLIENT_ID: &str = "Iv1.b507a08c87ecfe98";
const GITHUB: &str = "github.com";
const COPILOT_TOKEN_URL: &str = "https://api.github.com/copilot_internal/v2/token";
const DEFAULT_BASE_URL: &str = "https://api.individual.githubcopilot.com";
const POST_HEADERS: [(&str, &str); 2] = [
    ("accept", "application/json"),
    ("content-type", "application/x-www-form-urlencoded"),
];
const API_VERSION: &str = "2026-08-01";
const KNOWN_MODELS: [&str; 19] = [
    "gpt-4o",
    "gpt-4.1",
    "gpt-5",
    "gpt-5-mini",
    "gpt-5.1",
    "gpt-5.1-codex",
    "gpt-5.1-codex-max",
    "gpt-5.1-codex-mini",
    "gpt-5.2",
    "gpt-5.2-codex",
    "claude-haiku-4.5",
    "claude-opus-4.5",
    "claude-opus-4.6",
    "claude-sonnet-4",
    "claude-sonnet-4.5",
    "gemini-2.5-pro",
    "gemini-3-flash-preview",
    "gemini-3-pro-preview",
    "grok-code-fast-1",
];

fn login_data(provider_data: Option<&str>) -> Option<Map<String, Value>> {
    provider_data.map_or_else(|| Some(Map::new()), |data| serde_json::from_str(data).ok())
}

fn chat_url(base: &str) -> Option<Url> {
    let (scheme, _) = base.split_once("://")?;
    let url = Url::parse(base).ok()?;
    (matches!(scheme, "https" | "http")
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

fn login_base(data: &Map<String, Value>) -> Option<&str> {
    match data.get("baseUrl") {
        Some(base) => base.as_str().map(str::trim).filter(|base| !base.is_empty()),
        None if !data.contains_key("enterpriseUrl") => Some(DEFAULT_BASE_URL),
        None => None,
    }
}

pub fn stored_models(provider_data: Option<&str>) -> Option<(String, Vec<String>)> {
    let data = login_data(provider_data)?;
    let base = login_base(&data)?;
    chat_url(base)?;
    let ids: Vec<_> = data
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    let ids = if ids.is_empty() {
        KNOWN_MODELS.iter().map(|id| (*id).to_owned()).collect()
    } else {
        ids
    };
    Some((base.trim_end_matches('/').to_owned(), ids))
}

pub fn allows_inference_url(provider_data: Option<&str>, url: &str) -> bool {
    let Some(base) =
        login_data(provider_data).and_then(|data| login_base(&data).and_then(chat_url))
    else {
        return false;
    };
    chat_url(url).is_some_and(|target| target.origin() == base.origin())
}

const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const SLOW_DOWN_STEP: Duration = Duration::from_secs(5);
const CANCEL_CHECK: Duration = Duration::from_millis(100);
const EXPIRY_MARGIN_MS: i64 = 5 * 60 * 1000;

pub fn login_device(
    transport: &dyn CopilotTransport,
    domain: &str,
    show: impl FnOnce(&str, &str),
    cancelled: &dyn Fn() -> bool,
) -> Result<ProviderAuth, LoginError> {
    let domain = if domain.is_empty() { GITHUB } else { domain };
    let body = format!(
        "client_id={CLIENT_ID}&scope={}",
        percent_encode("user:email")
    );
    let device = reply(transport.post(
        &domain_url(domain, "/login/device/code"),
        &POST_HEADERS,
        &body,
    )?)?;
    let device_code = text(&device, "device_code").ok_or(LoginError::Malformed)?;
    let user_code = text(&device, "user_code").ok_or(LoginError::Malformed)?;
    let page = text(&device, "verification_uri").ok_or(LoginError::Malformed)?;
    let lifetime = device.get("expires_in").and_then(Value::as_u64);
    let mut interval =
        Duration::from_secs(device.get("interval").and_then(Value::as_u64).unwrap_or(5));
    let deadline = Instant::now() + Duration::from_secs(lifetime.ok_or(LoginError::Malformed)?);
    show(page, &format!("Enter code: {user_code}"));
    let poll = format!(
        "client_id={CLIENT_ID}&device_code={}&grant_type={}",
        percent_encode(device_code),
        percent_encode(DEVICE_GRANT)
    );
    let token_url = domain_url(domain, "/login/oauth/access_token");
    let mut next_poll = Instant::now();
    loop {
        if cancelled() {
            return Err(LoginError::Cancelled);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(LoginError::TimedOut);
        }
        if now < next_poll {
            thread::sleep(CANCEL_CHECK.min(next_poll.min(deadline) - now));
            continue;
        }
        let granted = reply(transport.post(&token_url, &POST_HEADERS, &poll)?)?;
        if let Some(github_token) = text(&granted, "access_token") {
            let (access, expires) = copilot_token(transport, domain, github_token)?;
            let mut data = Map::new();
            if domain != GITHUB {
                data.insert("enterpriseUrl".into(), json!(format!("https://{domain}")));
            }
            let base = base_url(&access);
            let models = enable_models(transport, &access, &base);
            data.insert("baseUrl".into(), json!(base));
            if !models.is_empty() {
                data.insert("models".into(), json!(models));
            }
            return Ok(ProviderAuth::OAuth {
                refresh: github_token.to_owned(),
                access,
                expires,
                provider_data: Some(Value::Object(data).to_string()),
            });
        }
        match text(&granted, "error") {
            Some("authorization_pending") => {}
            Some("slow_down") => interval += SLOW_DOWN_STEP,
            Some(error) => return Err(LoginError::Refused(error.to_owned())),
            None => return Err(LoginError::Malformed),
        }
        next_poll = Instant::now() + interval;
    }
}

pub fn refresh(
    transport: &dyn CopilotTransport,
    github_token: &str,
    provider_data: Option<&str>,
) -> Result<ProviderAuth, LoginError> {
    let enterprise = provider_data
        .and_then(|data| serde_json::from_str::<Value>(data).ok())
        .and_then(|data| data.get("enterpriseUrl")?.as_str().map(str::to_owned));
    let domain = enterprise
        .as_deref()
        .and_then(|url| url.strip_prefix("https://"))
        .unwrap_or(GITHUB);
    let (access, expires) = copilot_token(transport, domain, github_token)?;
    Ok(ProviderAuth::OAuth {
        refresh: github_token.to_owned(),
        access,
        expires,
        provider_data: provider_data.map(str::to_owned),
    })
}

fn enable_models(transport: &dyn CopilotTransport, token: &str, base: &str) -> Vec<&'static str> {
    let bearer = format!("Bearer {token}");
    let headers = [
        ("authorization", bearer.as_str()),
        ("content-type", "application/json"),
        ("openai-intent", "chat-policy"),
        ("x-interaction-type", "chat-policy"),
        ("x-github-api-version", API_VERSION),
    ];
    KNOWN_MODELS
        .into_iter()
        .filter(|model| {
            let url = format!("{base}/models/{model}/policy");
            matches!(
                transport.post(&url, &headers, r#"{"state": "enabled"}"#),
                Ok((200, _))
            )
        })
        .collect()
}

fn domain_url(domain: &str, path: &str) -> String {
    format!("https://{domain}{path}")
}

fn reply((status, body): (u16, String)) -> Result<Map<String, Value>, LoginError> {
    if status != 200 {
        return Err(LoginError::Status(status));
    }
    match serde_json::from_str(&body) {
        Ok(Value::Object(object)) => Ok(object),
        _ => Err(LoginError::Malformed),
    }
}

fn copilot_token(
    transport: &dyn CopilotTransport,
    domain: &str,
    github_token: &str,
) -> Result<(String, i64), LoginError> {
    let url = if domain == GITHUB {
        COPILOT_TOKEN_URL.to_owned()
    } else {
        domain_url(domain, "/copilot_internal/v2/token")
    };
    let bearer = format!("Bearer {github_token}");
    let headers = [
        ("authorization", bearer.as_str()),
        ("accept", "application/json"),
        ("editor-version", "vscode/1.107.0"),
        ("editor-plugin-version", "copilot-chat/0.35.0"),
        ("user-agent", "GitHubCopilotChat/0.35.0"),
        ("copilot-integration-id", "vscode-chat"),
    ];
    let (status, body) = transport.get(&url, &headers)?;
    if status != 200 {
        return Err(LoginError::Status(status));
    }
    let (token, expires_at, refresh_in) = match serde_json::from_str(&body) {
        Ok(Value::Object(reply)) => (
            text(&reply, "token")
                .ok_or(LoginError::Malformed)?
                .to_owned(),
            reply.get("expires_at").and_then(Value::as_i64),
            reply.get("refresh_in").and_then(Value::as_i64),
        ),
        _ => {
            let raw = body.trim_matches(|c: char| c.is_whitespace() || c == '"');
            if !raw.contains("tid=") && !raw.contains("proxy-ep=") {
                return Err(LoginError::Malformed);
            }
            (raw.to_owned(), None, None)
        }
    };
    let seconds = expires_at
        .or_else(|| field(&token, "exp=")?.parse().ok())
        .ok_or(LoginError::Malformed)?;
    let mut expires = seconds * 1000 - EXPIRY_MARGIN_MS;
    if let Some(after) = refresh_in {
        expires = expires.min(now_ms() + after * 1000);
    }
    Ok((token, expires))
}

fn field<'a>(token: &'a str, prefix: &str) -> Option<&'a str> {
    token
        .split(';')
        .find_map(|field| field.strip_prefix(prefix))
}

fn base_url(token: &str) -> String {
    match field(token, "proxy-ep=") {
        Some(host) => match host.strip_prefix("proxy.") {
            Some(api) => format!("https://api.{api}"),
            None => format!("https://{host}"),
        },
        None => DEFAULT_BASE_URL.to_owned(),
    }
}
