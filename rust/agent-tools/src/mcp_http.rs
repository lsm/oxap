use std::io::Read;
use std::sync::{mpsc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use reqwest::blocking::{Client, Response};
use reqwest::redirect::Policy;
use serde_json::Value;

use crate::mcp::Error;

const LIMIT: u64 = 4 * 1024 * 1024;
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
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(send(&call, timeout));
    });
    let start = Instant::now();
    loop {
        match receiver.recv_timeout(POLL) {
            Ok(Err(_)) if timeout.is_some_and(|limit| start.elapsed() >= limit) => {
                return Err(Error::Timeout)
            }
            Ok(outcome) => return outcome,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Error::Closed),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if cancelled() {
            return Err(Error::Cancelled);
        }
        if timeout.is_some_and(|limit| start.elapsed() >= limit) {
            return Err(Error::Timeout);
        }
    }
}

fn send(call: &Call, timeout: Option<Duration>) -> Result<Reply, Error> {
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
                .timeout(None)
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
    if let Some(limit) = timeout {
        request = request.timeout(limit);
    }
    if let Some(body) = &call.body {
        request = request.body(body.clone());
    }
    let response = request.send().map_err(transport)?;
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
        reply.body = answer(response, id)?;
    }
    Ok(reply)
}

fn answer(response: Response, id: u64) -> Result<String, Error> {
    let mut body = String::new();
    response.take(LIMIT + 1).read_to_string(&mut body)?;
    if body.len() as u64 > LIMIT {
        return Err(Error::InvalidResponse);
    }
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
