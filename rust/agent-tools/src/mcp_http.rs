use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};

use oxap_provider::SseParser;
use reqwest::redirect::Policy;
use reqwest::{Client, Response};
use serde_json::Value;
use tokio::runtime::Runtime;

use crate::mcp::{inbound_reply, Error};

const LIMIT: usize = 4 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Method {
    #[default]
    Post,
    Delete,
}

#[derive(Debug, Clone, Default)]
pub struct Call {
    pub url: String,
    pub method: Method,
    pub session: Option<String>,
    pub initialized: bool,
    pub body: Option<String>,
    pub id: Option<u64>,
    pub access: Option<String>,
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    pub body: String,
    pub session: Option<String>,
    pub challenge: Option<String>,
    pub unauthorized: bool,
}

pub fn call(
    call: Call,
    timeout: Option<Duration>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Reply, Error> {
    if cancelled() {
        return Err(Error::Cancelled);
    }
    let runtime = runtime()?;
    let start = Instant::now();
    let (sender, receiver) = mpsc::channel();
    let job = runtime.spawn(async move {
        let _ = sender.send(send(call).await);
    });
    loop {
        let remaining = timeout.map(|limit| limit.saturating_sub(start.elapsed()));
        match receiver.recv_timeout(remaining.map_or(POLL, |left| left.min(POLL))) {
            Ok(outcome) => return outcome,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Error::Closed),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if cancelled() {
            job.abort();
            return Err(Error::Cancelled);
        }
        if timeout.is_some_and(|limit| start.elapsed() >= limit) {
            job.abort();
            return Err(Error::Timeout);
        }
    }
}

pub fn notify(mut call: Call) {
    let Ok(runtime) = runtime() else { return };
    call.method = Method::Post;
    call.id = None;
    runtime.spawn(async move {
        let _ = tokio::time::timeout(Duration::from_secs(5), send(call)).await;
    });
}

fn runtime() -> Result<&'static Runtime, Error> {
    static RUNTIME: OnceLock<Result<Runtime, String>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .enable_all()
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(|error| Error::Io(std::io::Error::other(error.clone())))
}

async fn exchange(call: &Call) -> Result<Response, Error> {
    static FOLLOWING: OnceLock<Result<Client, String>> = OnceLock::new();
    static PINNED: OnceLock<Result<Client, String>> = OnceLock::new();
    let (shared, redirect) = if call.access.is_some() || !call.headers.is_empty() {
        (&PINNED, Policy::none())
    } else {
        (&FOLLOWING, Policy::default())
    };
    let client = shared
        .get_or_init(|| {
            Client::builder()
                .redirect(redirect)
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(|error| Error::Io(std::io::Error::other(error.clone())))?;
    let mut request = match call.method {
        Method::Post => client.post(&call.url),
        Method::Delete => client.delete(&call.url),
    }
    .header("Accept", "application/json, text/event-stream")
    .header("Content-Type", "application/json");
    if let Some(session) = &call.session {
        request = request.header("Mcp-Session-Id", session);
    }
    if call.initialized {
        request = request.header("MCP-Protocol-Version", "2025-03-26");
    }
    for (name, value) in &call.headers {
        request = request.header(name, value);
    }
    if let Some(access) = &call.access {
        request = request.header("Authorization", format!("Bearer {access}"));
    }
    if let Some(body) = &call.body {
        request = request.body(body.clone());
    }
    request.send().await.map_err(transport)
}

async fn send(mut call: Call) -> Result<Reply, Error> {
    let response = exchange(&call).await?;
    let mut reply = Reply::default();
    let status = response.status().as_u16();
    if status == 401 {
        reply.unauthorized = true;
        reply.challenge = header(&response, "www-authenticate");
        if call.access.is_some() || reply.challenge.is_some() {
            return Ok(reply);
        }
    }
    if !(200..300).contains(&status) {
        return Err(Error::HttpFailure);
    }
    reply.session = header(&response, "mcp-session-id");
    if let Some(id) = call.id {
        let is_stream = header(&response, "content-type").is_some_and(|content_type| {
            content_type.split(';').next().is_some_and(|media_type| {
                media_type.trim().eq_ignore_ascii_case("text/event-stream")
            })
        });
        reply.body = if is_stream {
            call.session = call.session.or_else(|| reply.session.clone());
            stream_answer(response, call, id).await?
        } else {
            answer(response, id).await?
        };
    }
    Ok(reply)
}

async fn stream_answer(mut response: Response, mut call: Call, id: u64) -> Result<String, Error> {
    let mut parser = SseParser::new();
    call.method = Method::Post;
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        for event in parser.feed(&chunk).map_err(|_| Error::InvalidResponse)? {
            let message: Value =
                serde_json::from_str(&event.data).map_err(|_| Error::InvalidResponse)?;
            if !message.is_object() {
                return Err(Error::InvalidResponse);
            }
            let message_id = message.get("id");
            if let Some(method) = message.get("method") {
                if let Some(request_id) = message_id {
                    call.body = Some(
                        inbound_reply(request_id, method.as_str().unwrap_or_default()).to_string(),
                    );
                    if !exchange(&call).await?.status().is_success() {
                        return Err(Error::HttpFailure);
                    }
                }
            } else if message_id.and_then(Value::as_u64) == Some(id) {
                return Ok(event.data);
            }
        }
    }
    Err(Error::Closed)
}

async fn answer(mut response: Response, id: u64) -> Result<String, Error> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if chunk.len() > LIMIT - bytes.len() {
            return Err(Error::InvalidResponse);
        }
        bytes.extend_from_slice(&chunk);
    }
    let body = String::from_utf8(bytes).map_err(|_| Error::InvalidResponse)?;
    let message: Value = serde_json::from_str(&body).map_err(|_| Error::InvalidResponse)?;
    if message.get("id").and_then(Value::as_u64) != Some(id) {
        return Err(Error::InvalidResponse);
    }
    Ok(body)
}

fn header(response: &Response, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)?
        .to_str()
        .ok()
        .map(str::to_string)
}

fn transport(error: reqwest::Error) -> Error {
    Error::Io(std::io::Error::other(error))
}
