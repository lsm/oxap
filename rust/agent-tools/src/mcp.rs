use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use crate::mcp_http::{self, Call, Method, Reply};
use crate::mcp_oauth_credentials::CredentialStore;
use oxap_auth::{keychain_service, SystemKeychain};
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::process::{kill_process, Pid, Signal};
use serde_json::{json, Value};

pub mod bridge;

const POLL: Duration = Duration::from_millis(100);
const EXIT_GRACE: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerConfig {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub endpoint: Option<String>,
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the MCP request was cancelled")]
    Cancelled,
    #[error("the MCP server did not answer in time")]
    Timeout,
    #[error("the MCP server closed its output")]
    Closed,
    #[error("the MCP server sent a malformed message")]
    InvalidResponse,
    #[error("unsupported MCP HTTP protocol version {0:?}")]
    UnsupportedVersion(String),
    #[error("the MCP server answered with a failing HTTP status")]
    HttpFailure,
    #[error("{0}")]
    OAuth(Box<crate::mcp_oauth_login::Error>),
    #[error("the MCP server answered with an error")]
    ServerError,
    #[error("the MCP configuration is malformed")]
    InvalidConfig,
    #[error("the MCP tool arguments are not JSON")]
    InvalidArguments,
    #[error("no MCP server offers this tool")]
    UnknownTool,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

struct Running {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: File,
}

pub struct Session {
    config: ServerConfig,
    running: Option<Running>,
    next_id: u64,
    pending: Vec<u8>,
    http_session: Option<String>,
    http_initialized: bool,
    http_access: Option<String>,
    oauth_store: Option<(PathBuf, String)>,
}

impl Session {
    pub fn new(config: ServerConfig) -> Self {
        Session {
            config,
            running: None,
            next_id: 1,
            pending: Vec::new(),
            http_session: None,
            http_initialized: false,
            http_access: None,
            oauth_store: None,
        }
    }

    pub fn config(&self) -> &ServerConfig {
        &self.config
    }

    pub fn set_headers(&mut self, headers: Vec<(String, String)>) {
        self.config.headers = headers;
        self.http_access = None;
    }

    pub fn set_initialized(&mut self) {
        self.http_initialized = true;
    }

    fn http_call(&self, method: Method, body: Option<String>, id: Option<u64>) -> Call {
        Call {
            url: self.config.endpoint.clone().unwrap_or_default(),
            method,
            session: self.http_session.clone(),
            initialized: self.http_initialized,
            body,
            id,
            headers: self.config.headers.clone(),
            access: self.http_access.clone(),
        }
    }

    fn http_exchange(
        &mut self,
        mut call: Call,
        timeout: Option<Duration>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Reply, Error> {
        let static_auth = call
            .headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("authorization"));
        if static_auth {
            return mcp_http::call(call, timeout, cancelled);
        }
        let default_store;
        let store = if let Some(store) = &self.oauth_store {
            Some(store)
        } else {
            default_store = std::env::home_dir().map(|home| (home, keychain_service()));
            default_store.as_ref()
        };
        let access = |rejected| match store {
            Some((home, service)) => CredentialStore {
                home,
                keychain: &SystemKeychain,
                service,
            }
            .access(&call.url, rejected)
            .map_err(|err| Error::OAuth(Box::new(err))),
            None => Ok(None),
        };
        call.access = access(None)?;
        self.http_access.clone_from(&call.access);
        let reply = mcp_http::call(call.clone(), timeout, cancelled)?;
        if reply.unauthorized {
            if let Some(rejected) = call.access.as_deref() {
                call.access = Some(access(Some(rejected))?.ok_or(Error::HttpFailure)?);
                self.http_access.clone_from(&call.access);
                return mcp_http::call(call, timeout, cancelled);
            }
            if let Some(challenge) = &reply.challenge {
                crate::mcp_oauth::discover(&call.url, challenge)
                    .map_err(|err| Error::OAuth(Box::new(err.into())))?;
            }
        }
        Ok(reply)
    }

    pub fn request(
        &mut self,
        method: &str,
        params: &Value,
        timeout: Option<Duration>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Value, Error> {
        let response = self.request_bytes(method, params, timeout, cancelled)?;
        serde_json::from_slice(&response).map_err(|_| Error::InvalidResponse)
    }

    fn request_bytes(
        &mut self,
        method: &str,
        params: &Value,
        timeout: Option<Duration>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, Error> {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        let id = self.next_id;
        self.next_id += 1;
        if self.config.endpoint.is_some() {
            let body =
                json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
            let call = self.http_call(Method::Post, Some(body), Some(id));
            let reply = match self.http_exchange(call, timeout, cancelled) {
                Err(Error::Cancelled) => {
                    let body = json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": id, "reason": "cancelled"}}).to_string();
                    mcp_http::notify(self.http_call(Method::Post, Some(body), None));
                    return Err(Error::Cancelled);
                }
                other => other?,
            };
            if reply.unauthorized {
                return Err(Error::HttpFailure);
            }
            if let Some(session) = reply.session {
                self.http_session = Some(session);
            }
            return Ok(reply.body.into_bytes());
        }
        self.start()?;
        if cancelled() {
            return Err(Error::Cancelled);
        }
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let start = Instant::now();
        loop {
            if cancelled() {
                let _ = self.notify(
                    "notifications/cancelled",
                    &json!({"requestId": id, "reason": "cancelled"}),
                );
                return Err(Error::Cancelled);
            }
            let mut matched = None;
            while let Some(end) = self.pending.iter().position(|&byte| byte == b'\n') {
                let line: Vec<u8> = self.pending.drain(..=end).collect();
                if line.trim_ascii().is_empty() {
                    continue;
                }
                let message: Value =
                    serde_json::from_slice(&line).map_err(|_| Error::InvalidResponse)?;
                if !message.is_object() {
                    return Err(Error::InvalidResponse);
                }
                if answers(&message, id) {
                    matched = Some(line);
                } else {
                    self.serve_inbound(&message)?;
                }
            }
            if let Some(message) = matched {
                return Ok(message);
            }
            if timeout.is_some_and(|limit| start.elapsed() >= limit) {
                return Err(Error::Timeout);
            }
            self.fill()?;
        }
    }

    pub fn notify(&mut self, method: &str, params: &Value) -> Result<(), Error> {
        if self.config.endpoint.is_some() {
            let body = json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string();
            let call = self.http_call(Method::Post, Some(body), None);
            let reply = self.http_exchange(call, Some(Duration::from_secs(5)), &|| false)?;
            return if reply.unauthorized {
                Err(Error::HttpFailure)
            } else {
                Ok(())
            };
        }
        self.start()?;
        self.write(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    fn start(&mut self) -> Result<(), Error> {
        if self.running.is_some() {
            return Ok(());
        }
        let mut child = Command::new(&self.config.command)
            .args(&self.config.args)
            .env_clear()
            .envs(self.config.env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take();
        let stdout = File::from(OwnedFd::from(child.stdout.take().unwrap()));
        self.running = Some(Running {
            child,
            stdin,
            stdout,
        });
        Ok(())
    }

    fn write(&mut self, message: &Value) -> Result<(), Error> {
        let mut line = serde_json::to_vec(message).map_err(std::io::Error::from)?;
        line.push(b'\n');
        let running = self.running.as_mut().ok_or(Error::Closed)?;
        let stdin = running.stdin.as_mut().ok_or(Error::Closed)?;
        stdin.write_all(&line)?;
        stdin.flush()?;
        Ok(())
    }

    fn fill(&mut self) -> Result<(), Error> {
        let running = self.running.as_mut().ok_or(Error::Closed)?;
        let mut fds = [PollFd::new(&running.stdout, PollFlags::IN)];
        match poll(&mut fds, Some(&Timespec::try_from(POLL).unwrap())) {
            Ok(0) | Err(rustix::io::Errno::INTR) => return Ok(()),
            Ok(_) => {}
            Err(errno) => return Err(Error::Io(errno.into())),
        }
        let mut chunk = [0u8; 64 * 1024];
        let read = match running.stdout.read(&mut chunk) {
            Ok(0) => return Err(Error::Closed),
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        self.pending.extend_from_slice(&chunk[..read]);
        Ok(())
    }

    fn serve_inbound(&mut self, message: &Value) -> Result<(), Error> {
        let (Some(method), Some(id)) = (message["method"].as_str(), message.get("id")) else {
            return Ok(());
        };
        self.write(&inbound_reply(id, method))
    }
}

pub(crate) fn inbound_reply(id: &Value, method: &str) -> Value {
    if method == "ping" {
        json!({"jsonrpc": "2.0", "id": id, "result": {}})
    } else {
        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}})
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.config.endpoint.is_some() && self.http_session.is_some() {
            let call = self.http_call(Method::Delete, None, None);
            let _ = self.http_exchange(call, Some(Duration::from_secs(1)), &|| false);
        }
        let Some(mut running) = self.running.take() else {
            return;
        };
        drop(running.stdin.take());
        if exited_within(&mut running.child, EXIT_GRACE) {
            return;
        }
        if let Some(pid) = Pid::from_raw(running.child.id() as i32) {
            let _ = kill_process(pid, Signal::TERM);
        }
        if !exited_within(&mut running.child, EXIT_GRACE) {
            let _ = running.child.kill();
            let _ = running.child.wait();
        }
    }
}

fn answers(message: &Value, id: u64) -> bool {
    message.get("method").is_none()
        && (message.get("result").is_some() || message.get("error").is_some())
        && message["id"].as_u64() == Some(id)
}

fn exited_within(child: &mut Child, grace: Duration) -> bool {
    let start = Instant::now();
    loop {
        if !matches!(child.try_wait(), Ok(None)) {
            return true;
        }
        if start.elapsed() >= grace {
            return false;
        }
        sleep(Duration::from_millis(5));
    }
}
