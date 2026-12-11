use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use serde_json::Value;

use crate::stdio::{self, Ids, WireError};
use crate::Hub;

pub const DEFAULT_ADDR: &str = "127.0.0.1:6270";
pub const DEFAULT_MAX_CONNECTIONS: usize = 64;
const MAX_HEADER_BYTES: usize = 64 << 10;
const DRAIN_BYTES: u64 = 256 << 10;
const MAX_BODY_BYTES: u64 = 16 << 20;
const CHUNK_EXCESS: u64 = 16 << 10;
const DRAIN_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

pub const DEFAULT_HEADER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
pub const DEFAULT_SUBSCRIPTION_HOLD: std::time::Duration = std::time::Duration::from_secs(30);
pub const DEFAULT_KEEPALIVE: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Clone, Debug, Default)]
pub struct HttpOptions {
    pub host_allowlist: Vec<String>,
    pub max_connections: usize,
    pub header_timeout: Option<std::time::Duration>,
    pub subscription_hold: Option<std::time::Duration>,
    pub keepalive: Option<std::time::Duration>,
}

struct Served {
    hub: Hub,
    allow: Vec<String>,
    ids: Ids,
    open: AtomicUsize,
    max: usize,
    header_timeout: std::time::Duration,
    hold_for: std::time::Duration,
    keepalive: std::time::Duration,
    held: Arc<Held>,
    stopping: Arc<std::sync::RwLock<stdio::Stopping>>,
    finishing: std::sync::atomic::AtomicBool,
    done: Arc<std::sync::atomic::AtomicBool>,
    local: Option<std::net::SocketAddr>,
    attached: Arc<AtomicUsize>,
}

type Held =
    std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, crate::Subscription)>>;

fn reap(held: &std::sync::Weak<Held>, hold_for: std::time::Duration) {
    loop {
        let Some(held) = held.upgrade() else {
            return;
        };
        let now = std::time::Instant::now();
        let mut holding = held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let expired: Vec<String> = holding
            .iter()
            .filter(|(_, (deadline, _))| *deadline <= now)
            .map(|(id, _)| id.clone())
            .collect();
        let released: Vec<_> = expired.iter().filter_map(|id| holding.remove(id)).collect();
        let wait = holding
            .values()
            .map(|(deadline, _)| deadline.saturating_duration_since(now))
            .min()
            .unwrap_or(hold_for)
            .max(std::time::Duration::from_millis(1));
        drop(holding);
        drop(held);
        drop(released);
        std::thread::sleep(wait);
    }
}

#[derive(Clone)]
pub struct Signals {
    hub: Hub,
    stopping: Arc<std::sync::RwLock<stdio::Stopping>>,
    seen: Arc<AtomicUsize>,
    done: Arc<std::sync::atomic::AtomicBool>,
    local: Arc<std::sync::OnceLock<std::net::SocketAddr>>,
}

impl Signals {
    pub fn new(hub: &Hub) -> Self {
        Self {
            hub: hub.clone(),
            stopping: Arc::default(),
            seen: Arc::default(),
            done: Arc::default(),
            local: Arc::default(),
        }
    }

    pub fn signal(&self, count: usize) -> Option<oxap_protocol::EndpointShutdownResponse> {
        use oxap_protocol::ShutdownMode;
        let local = self.local.get().copied();
        if count > 2 {
            wake(&self.done, local);
            return None;
        }
        let mut stopping = self
            .stopping
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.seen.fetch_max(count, Ordering::SeqCst) >= count {
            return None;
        }
        let wanted = if count >= 2 || stopping.mode == Some(ShutdownMode::FORCE) {
            ShutdownMode::FORCE
        } else {
            ShutdownMode::GRACEFUL
        };
        let request = stdio::Request {
            request: serde_json::value::to_raw_value(&serde_json::json!({ "mode": wanted })).ok(),
            ..stdio::Request::default()
        };
        let watching = stopping.draining;
        let (answer, finished) = stdio::shutdown(&self.hub, &request, &mut stopping);
        if finished {
            wake(&self.done, local);
        } else if stopping.draining && !watching {
            watch(&self.hub, &self.done, local);
        }
        let answer = serde_json::from_value(answer.ok()?).ok()?;
        (stopping.mode == Some(wanted)).then_some(answer)
    }
}

pub fn serve_http(hub: &Hub, listener: TcpListener, options: &HttpOptions) -> std::io::Result<()> {
    serve_http_signalled(&Signals::new(hub), listener, options)
}

pub fn serve_http_signalled(
    signals: &Signals,
    listener: TcpListener,
    options: &HttpOptions,
) -> std::io::Result<()> {
    let hub = &signals.hub;
    if let Ok(local) = listener.local_addr() {
        let _ = signals.local.set(local);
    }
    let served = Arc::new(Served {
        hub: hub.clone(),
        allow: options
            .host_allowlist
            .iter()
            .map(|host| host.trim().to_ascii_lowercase())
            .collect(),
        ids: Ids::default(),
        open: AtomicUsize::new(0),
        max: match options.max_connections {
            0 => DEFAULT_MAX_CONNECTIONS,
            max => max,
        },
        header_timeout: options.header_timeout.unwrap_or(DEFAULT_HEADER_TIMEOUT),
        hold_for: options
            .subscription_hold
            .unwrap_or(DEFAULT_SUBSCRIPTION_HOLD),
        keepalive: options
            .keepalive
            .filter(|keepalive| !keepalive.is_zero())
            .unwrap_or(DEFAULT_KEEPALIVE),
        held: Arc::default(),
        stopping: signals.stopping.clone(),
        finishing: std::sync::atomic::AtomicBool::new(false),
        done: signals.done.clone(),
        local: listener.local_addr().ok(),
        attached: Arc::default(),
    });
    let (held, hold_for) = (Arc::downgrade(&served.held), served.hold_for);
    std::thread::spawn(move || reap(&held, hold_for));
    if served.done.load(Ordering::SeqCst) {
        return Ok(());
    }
    for stream in listener.incoming() {
        if served.done.load(Ordering::SeqCst) {
            return Ok(());
        }
        let stream = match stream {
            Ok(stream) => stream,
            Err(err) => match accepted(&err) {
                Accept::Again => continue,
                Accept::Later => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                }
                Accept::Stop => return Err(err),
            },
        };
        if served.open.fetch_add(1, Ordering::SeqCst) >= served.max {
            served.open.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let served = served.clone();
        std::thread::spawn(move || {
            let _slot = Slot(&served.open);
            let _ = served.connection(stream);
            if served.finishing.load(Ordering::SeqCst) {
                wake(&served.done, served.local);
            }
        });
    }
    Ok(())
}

fn watch(
    hub: &Hub,
    done: &Arc<std::sync::atomic::AtomicBool>,
    local: Option<std::net::SocketAddr>,
) {
    let (hub, done) = (hub.clone(), done.clone());
    std::thread::spawn(move || {
        while !done.load(Ordering::SeqCst) && !stdio::Stopping::drained(&hub) {
            std::thread::sleep(stdio::DRAIN_POLL);
        }
        wake(&done, local);
    });
}

fn wake(done: &std::sync::atomic::AtomicBool, local: Option<std::net::SocketAddr>) {
    done.store(true, Ordering::SeqCst);
    if let Some(local) = local {
        let _ = TcpStream::connect(local);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Accept {
    Again,
    Later,
    Stop,
}

fn accepted(err: &std::io::Error) -> Accept {
    use std::io::ErrorKind;
    match err.kind() {
        ErrorKind::ConnectionAborted
        | ErrorKind::ConnectionReset
        | ErrorKind::ConnectionRefused
        | ErrorKind::Interrupted
        | ErrorKind::WouldBlock
        | ErrorKind::TimedOut => Accept::Again,
        _ if matches!(err.raw_os_error(), Some(23 | 24)) => Accept::Later,
        _ => Accept::Stop,
    }
}

struct Closing<'a>(&'a TcpStream);

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

struct Slot<'a>(&'a AtomicUsize);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(crate) struct Asked {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) query: Vec<(String, String)>,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) rest: Vec<u8>,
}

impl Asked {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn query(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

pub(crate) struct Answer {
    pub(crate) status: u16,
    pub(crate) content_type: &'static str,
    pub(crate) allow: Option<&'static str>,
    pub(crate) body: Vec<u8>,
    pub(crate) events: Option<Events>,
    pub(crate) held: Option<crate::Held>,
}

pub(crate) enum Events {
    Live(crate::Subscription),
    Gap(oxap_adapter::ReplayGap),
}

fn decode(text: &str, plus_is_space: bool) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = || std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok();
        match (
            bytes[at],
            hex().and_then(|hex| u8::from_str_radix(hex, 16).ok()),
        ) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 3;
            }
            (b'+', _) if plus_is_space => {
                out.push(b' ');
                at += 1;
            }
            (byte, _) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

enum Head {
    Read(Vec<u8>, Vec<u8>),
    TooLarge(Vec<u8>),
    Gone,
}

fn drain(stream: &TcpStream, cap: u64) {
    let deadline = std::time::Instant::now() + DRAIN_WAIT;
    let mut left = cap;
    let mut chunk = [0u8; 4096];
    while left > 0 {
        let wait = deadline.saturating_duration_since(std::time::Instant::now());
        if wait.is_zero() || stream.set_read_timeout(Some(wait)).is_err() {
            return;
        }
        let want = chunk.len().min(left as usize);
        match (&*stream).read(&mut chunk[..want]) {
            Ok(0) | Err(_) => return,
            Ok(read) => left -= read as u64,
        }
    }
}

fn too_large() -> (u16, WireError) {
    (
        413,
        stdio::wire("request_too_large", "request body exceeds the daemon limit"),
    )
}

fn json_media(header: &str) -> bool {
    let (media, mut rest) = header.split_at(header.find(';').unwrap_or(header.len()));
    if !media.trim().eq_ignore_ascii_case("application/json") {
        return false;
    }
    let mut seen = std::collections::HashMap::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return true;
        }
        match media_parameter(rest) {
            Some((key, value, after)) => {
                let earlier = seen.insert(key.to_ascii_lowercase(), value.clone());
                if earlier.is_some_and(|earlier| earlier != value) {
                    return false;
                }
                rest = after;
            }
            None => return rest.trim() == ";",
        }
    }
}

fn token_end(text: &str) -> usize {
    text.find(|c: char| !c.is_ascii_graphic() || "()<>@,;:\\\"/[]?=".contains(c))
        .unwrap_or(text.len())
}

fn media_parameter(text: &str) -> Option<(&str, String, &str)> {
    let text = text.trim_start().strip_prefix(';')?.trim_start();
    let end = token_end(text);
    let (key, text) = text.split_at(end);
    if key.is_empty() {
        return None;
    }
    let text = text.trim_start().strip_prefix('=')?.trim_start();
    if let Some(quoted) = text.strip_prefix('"') {
        let mut value = String::new();
        let mut escaped = false;
        for (at, c) in quoted.char_indices() {
            match c {
                _ if escaped => {
                    escaped = false;
                    value.push(c);
                }
                '\\' => escaped = true,
                '"' => return Some((key, value, &quoted[at + 1..])),
                _ => value.push(c),
            }
        }
        return None;
    }
    let end = token_end(text);
    if end == 0 {
        return None;
    }
    Some((key, text[..end].to_owned(), &text[end..]))
}

enum Refused {
    TooLarge,
    Unreadable,
}

struct Reading<'a> {
    stream: &'a TcpStream,
    held: Vec<u8>,
    at: usize,
    deadline: std::time::Instant,
}

impl Reading<'_> {
    fn fill(&mut self) -> bool {
        if self.at < self.held.len() {
            return true;
        }
        let wait = self
            .deadline
            .saturating_duration_since(std::time::Instant::now());
        if wait.is_zero() || self.stream.set_read_timeout(Some(wait)).is_err() {
            return false;
        }
        let mut chunk = [0u8; 8192];
        match self.stream.read(&mut chunk) {
            Ok(0) | Err(_) => false,
            Ok(read) => {
                self.held = chunk[..read].to_vec();
                self.at = 0;
                true
            }
        }
    }

    fn exact(&mut self, length: usize) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(length.min(1 << 20));
        while out.len() < length {
            if !self.fill() {
                return None;
            }
            let take = (length - out.len()).min(self.held.len() - self.at);
            out.extend_from_slice(&self.held[self.at..self.at + take]);
            self.at += take;
        }
        Some(out)
    }

    fn line(&mut self) -> Option<Vec<u8>> {
        let mut line = Vec::new();
        loop {
            if !self.fill() || line.len() > 4096 {
                return None;
            }
            let byte = self.held[self.at];
            self.at += 1;
            if byte == b'\n' {
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Some(line);
            }
            line.push(byte);
        }
    }

    fn chunked(&mut self) -> Result<Vec<u8>, Refused> {
        let mut body = Vec::new();
        let mut excess: u64 = 0;
        loop {
            let line = self.line().ok_or(Refused::Unreadable)?;
            let text = String::from_utf8_lossy(&line);
            let size = text.split(';').next().unwrap_or_default().trim();
            let size = u64::from_str_radix(size, 16).map_err(|_| Refused::Unreadable)?;
            excess = (excess + line.len() as u64 + 2)
                .saturating_sub(16u64.saturating_add(size.saturating_mul(2)));
            if excess > CHUNK_EXCESS {
                return Err(Refused::Unreadable);
            }
            if size == 0 {
                while !self.line().ok_or(Refused::Unreadable)?.is_empty() {}
                return Ok(body);
            }
            if (body.len() as u64)
                .checked_add(size)
                .is_none_or(|total| total > MAX_BODY_BYTES)
            {
                return Err(Refused::TooLarge);
            }
            body.extend(self.exact(size as usize).ok_or(Refused::Unreadable)?);
            if !self.line().ok_or(Refused::Unreadable)?.is_empty() {
                return Err(Refused::Unreadable);
            }
        }
    }
}

fn declared(asked: &Asked) -> u64 {
    asked
        .header("Content-Length")
        .and_then(|length| length.trim().parse().ok())
        .unwrap_or(0)
}

fn read_head(stream: &TcpStream, budget: std::time::Duration) -> std::io::Result<Head> {
    let deadline = std::time::Instant::now() + budget;
    let mut head = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return Ok(Head::Gone);
        }
        stream.set_read_timeout(Some(left))?;
        let read = match (&*stream).read(&mut chunk) {
            Ok(read) => read,
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Ok(Head::Gone)
            }
            Err(err) => return Err(err),
        };
        if read == 0 {
            return Ok(Head::Gone);
        }
        head.extend_from_slice(&chunk[..read]);
        if let Some(end) = head.windows(4).position(|window| window == b"\r\n\r\n") {
            let rest = head.split_off(end + 4);
            return Ok(Head::Read(head, rest));
        }
        if head.len() > MAX_HEADER_BYTES {
            return Ok(Head::TooLarge(head));
        }
    }
}

impl Served {
    fn connection(&self, stream: TcpStream) -> std::io::Result<()> {
        let (head, rest) = match read_head(&stream, self.header_timeout)? {
            Head::Read(head, rest) => (head, rest),
            Head::TooLarge(head) => {
                return respond(
                    &stream,
                    &plain(431, "431 Request Header Fields Too Large\n"),
                    !head.starts_with(b"HEAD "),
                )
            }
            Head::Gone => return Ok(()),
        };
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut parsed = httparse::Request::new(&mut headers);
        if !matches!(parsed.parse(&head), Ok(httparse::Status::Complete(_))) {
            return respond(
                &stream,
                &plain(400, "400 Bad Request\n"),
                !head.starts_with(b"HEAD "),
            );
        }
        let target = parsed.path.unwrap_or("/");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let asked = Asked {
            method: parsed.method.unwrap_or("GET").to_owned(),
            path: path.to_owned(),
            query: query
                .split('&')
                .filter(|pair| !pair.is_empty())
                .map(|pair| {
                    let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                    (decode(key, true), decode(value, true))
                })
                .collect(),
            headers: parsed
                .headers
                .iter()
                .map(|header| {
                    (
                        header.name.to_owned(),
                        String::from_utf8_lossy(header.value).into_owned(),
                    )
                })
                .collect(),
            rest,
        };
        let mut consumed = false;
        let codings = asked
            .headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case("Transfer-Encoding"))
            .count();
        let lengths: Vec<&str> = asked
            .headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case("Content-Length"))
            .map(|(_, value)| value.trim())
            .collect();
        let unreadable_length = lengths.iter().any(|length| {
            *length != lengths[0]
                || length.is_empty()
                || !length.bytes().all(|b| b.is_ascii_digit())
        });
        let other_coding = asked
            .header("Transfer-Encoding")
            .is_some_and(|coding| !coding.trim().eq_ignore_ascii_case("chunked"));
        if codings > 1 || (codings == 1 && !lengths.is_empty()) || unreadable_length || other_coding
        {
            respond(
                &stream,
                &plain(400, "400 Bad Request\n"),
                asked.method != "HEAD",
            )?;
            drain(&stream, DRAIN_BYTES);
            return Ok(());
        }
        let mut answer = self.answer(&asked, &stream, &mut consumed);
        stream.set_write_timeout(Some(self.header_timeout))?;
        if let Some(events) = answer.events.take() {
            return stream_events(&stream, events, asked.method != "HEAD", self.keepalive);
        }
        respond(&stream, &answer, asked.method != "HEAD")?;
        drop(answer.held.take());
        if !consumed {
            let left = if asked.header("Transfer-Encoding").is_some() {
                DRAIN_BYTES
            } else {
                declared(&asked).saturating_sub(asked.rest.len() as u64)
            };
            drain(&stream, left.min(DRAIN_BYTES));
        }
        Ok(())
    }

    fn answer(&self, asked: &Asked, stream: &TcpStream, consumed: &mut bool) -> Answer {
        if asked.header("Origin").is_some() {
            return self.refused(
                403,
                stdio::wire(
                    "cross_origin_request",
                    "the daemon does not serve cross-origin requests",
                ),
                "",
                None,
            );
        }
        if !self.allow.is_empty() {
            let host = asked
                .header("Host")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let name = match host.rsplit_once(':') {
                Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name,
                _ => host.as_str(),
            };
            let name = name.trim_start_matches('[').trim_end_matches(']');
            if !self
                .allow
                .iter()
                .any(|allowed| allowed.trim_start_matches('[').trim_end_matches(']') == name)
            {
                return self.refused(
                    403,
                    stdio::wire(
                        "unrecognized_host",
                        "unrecognized Host header; this daemon serves loopback clients only",
                    ),
                    "",
                    None,
                );
            }
        }
        let raw: Vec<&str> = asked
            .path
            .strip_prefix('/')
            .unwrap_or_default()
            .split('/')
            .collect();
        if !asked.path.starts_with('/') || raw.iter().any(|segment| segment.is_empty()) {
            return plain(404, "404 page not found\n");
        }
        let decoded: Vec<String> = raw.iter().map(|segment| decode(segment, false)).collect();
        let segments: Vec<&str> = decoded.iter().map(String::as_str).collect();
        let method = if asked.method == "HEAD" {
            "GET"
        } else {
            asked.method.as_str()
        };
        let (allowed, op, session, adapter) = match segments.as_slice() {
            ["adapters"] => ("GET", "adapters", "", ""),
            ["adapters", name, "capabilities"] => ("GET", "capabilities", "", *name),
            ["adapters", name, "sessions"] => ("POST", "open", "", *name),
            ["adapters", name, "work"] => ("POST", "work.start", "", *name),
            ["work"] => ("GET", "work.list", "", ""),
            ["work", "capabilities"] => ("GET", "work.capabilities", "", ""),
            ["work", "sessions", id] => ("GET", "work.status", *id, ""),
            ["work", "sessions", id, "send"] => ("POST", "work.send", *id, ""),
            ["work", "sessions", id, "stop"] => ("POST", "work.stop", *id, ""),
            ["work", "sessions", id, "read"] => ("GET", "work.read", *id, ""),
            ["shutdown"] => ("POST", "shutdown", "", ""),
            ["sessions"] => ("GET", "sessions", "", ""),
            ["sessions", "history"] => ("GET", "history", "", ""),
            ["sessions", id, "state"] => ("GET", "state", *id, ""),
            ["sessions", id, "skills"] => ("GET", "skills", *id, ""),
            ["sessions", id, "tools"] => ("GET", "tools", *id, ""),
            ["sessions", id, "models"] => ("GET", "models", *id, ""),
            ["sessions", id, "events"] => ("GET", "events", *id, ""),
            ["sessions", id, "transcript"] => ("GET", "transcript", *id, ""),
            ["sessions", id, "submit"] => ("POST", "submit", *id, ""),
            ["sessions", id, "resolve"] => ("POST", "resolve", *id, ""),
            ["sessions", id, "cancel"] => ("POST", "cancel", *id, ""),
            ["sessions", id, "task-output"] => ("POST", "task_output", *id, ""),
            ["sessions", id, "settings"] => ("POST", "settings", *id, ""),
            ["sessions", id, "close"] => ("POST", "close", *id, ""),
            _ => return plain(404, "404 page not found\n"),
        };
        if method != allowed {
            return Answer {
                allow: Some(if allowed == "GET" {
                    "GET, HEAD"
                } else {
                    allowed
                }),
                ..plain(405, "Method Not Allowed\n")
            };
        }
        if op == "shutdown" {
            return self.shutdown(asked, stream, consumed);
        }
        let _admission = if matches!(op, "open" | "submit" | "work.start" | "work.send") {
            let admission = self
                .stopping
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let gated = !json_media(asked.header("Content-Type").unwrap_or_default())
                || declared(asked) > MAX_BODY_BYTES;
            if admission.mode.is_some() && !gated {
                return self.refused(
                    503,
                    stdio::wire(
                        "shutting_down",
                        "the endpoint is shutting down and admits no new work",
                    ),
                    "",
                    None,
                );
            }
            Some(admission)
        } else {
            None
        };
        if op == "events" {
            return self.events(asked, session);
        }
        if op.starts_with("work.") {
            return self.work(op, asked, stream, consumed, session, adapter);
        }
        let mut request = stdio::Request {
            op: op.to_owned(),
            session_id: session.to_owned(),
            adapter: adapter.to_owned(),
            cursor: asked.query("cursor").unwrap_or_default().to_owned(),
            ..stdio::Request::default()
        };
        if matches!(op, "tools" | "skills" | "models") {
            request.allow_degraded_features = asked
                .query
                .iter()
                .filter(|(key, _)| key == "allow_degraded")
                .map(|(_, value)| value.clone())
                .collect();
        }
        let mut body = Vec::new();
        if matches!(
            op,
            "submit" | "resolve" | "cancel" | "task_output" | "settings" | "open"
        ) {
            body = match self.body(asked, stream, consumed) {
                Ok(body) => body,
                Err((status, error)) => return self.refused(status, error, "", None),
            };
            let named = serde_json::from_slice::<Value>(&body).unwrap_or_default();
            if stdio::retired(&named) && !named["id"].as_str().is_some_and(|id| !id.is_empty()) {
                return self.refused(
                    400,
                    stdio::wire(
                        "schema_invalid",
                        "the request envelope does not satisfy envelope.schema.json",
                    ),
                    session,
                    None,
                );
            }
            match serde_json::value::RawValue::from_string(
                String::from_utf8_lossy(&body).into_owned(),
            ) {
                Ok(raw) => request.request = Some(raw),
                Err(err) => return self.refused(400, stdio::wire("malformed_json", err), "", None),
            }
        }
        if op == "transcript" {
            request.limit = asked
                .query("limit")
                .map(|limit| limit.parse::<i64>().unwrap_or(0));
        }
        if let Some(limit) = asked.query("limit").filter(|_| op == "history") {
            match limit.parse::<i64>() {
                Ok(limit) => request.limit = Some(limit),
                Err(_) => {
                    return self.refused(
                        400,
                        stdio::wire("invalid_request", oxap_binding::Error::InvalidLimit),
                        session,
                        None,
                    )
                }
            }
        }
        if op == "open" {
            let opened = stdio::open(
                &self.hub,
                &request,
                &self.ids,
                || stdio::Attached::claim(&self.attached, usize::MAX),
                usize::MAX,
            );
            return match opened {
                Ok((value, pump, held)) => {
                    if let (Some(pump), Some(id)) = (pump, value["session_id"].as_str()) {
                        self.hold(id, pump.subscription);
                    }
                    Answer {
                        held: Some(held),
                        ..json(200, &value)
                    }
                }
                Err(error) => {
                    let status = status_of(error.code);
                    self.refused(status, error, session, Some(body.as_slice()))
                }
            };
        }
        let answered = stdio::dispatch(&self.hub, &request, &self.ids, usize::MAX);
        let published = stdio::publication(&self.hub, &request);
        let answer = match answered {
            Ok(Value::Null) if op == "close" => Answer {
                status: 204,
                content_type: "",
                allow: None,
                body: Vec::new(),
                events: None,
                held: None,
            },
            Ok(value) => json(200, &value),
            Err(error) => {
                let status = status_of(error.code);
                let correlated = (!body.is_empty()).then_some(body.as_slice());
                self.refused(status, error, session, correlated)
            }
        };
        Answer {
            held: published,
            ..answer
        }
    }

    fn hold(&self, id: &str, subscription: crate::Subscription) {
        let deadline = std::time::Instant::now() + self.hold_for;
        let previous = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id.to_owned(), (deadline, subscription));
        drop(previous);
    }

    fn take_held(&self, id: &str) -> Option<crate::Subscription> {
        self.held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(id)
            .map(|(_, subscription)| subscription)
    }

    fn work(
        &self,
        op: &str,
        asked: &Asked,
        stream: &TcpStream,
        consumed: &mut bool,
        session: &str,
        adapter: &str,
    ) -> Answer {
        let id = oxap_protocol::SessionId::from(session);
        let mut raw = None;
        if matches!(op, "work.start" | "work.send") {
            let body = match self.body(asked, stream, consumed) {
                Ok(body) => body,
                Err((status, error)) => return self.refused(status, error, "", None),
            };
            let object =
                serde_json::from_slice::<Value>(&body).is_ok_and(|value| value.is_object());
            match serde_json::value::RawValue::from_string(
                String::from_utf8_lossy(&body).into_owned(),
            ) {
                Ok(body) if object => raw = Some(body),
                _ => {
                    return self.refused(
                        400,
                        stdio::wire("malformed_json", "the request body is not a JSON envelope"),
                        "",
                        None,
                    )
                }
            }
        }
        let answered = match op {
            "work.start" => crate::workwire::start(&self.hub, adapter, raw.as_deref()),
            "work.send" => crate::workwire::send(&self.hub, &id, raw.as_deref()),
            "work.capabilities" => crate::workwire::capabilities(&self.hub),
            "work.status" => crate::workwire::status(&self.hub, &id),
            "work.stop" => crate::workwire::stop(&self.hub, &id),
            "work.read" => {
                let after = match asked.query("after") {
                    None => None,
                    Some(after) => match after
                        .parse::<u64>()
                        .ok()
                        .filter(|_| after.bytes().all(|byte| byte.is_ascii_digit()))
                    {
                        Some(after) => Some(after),
                        None => {
                            return self.refused(
                                400,
                                stdio::wire("invalid_request", "after is a whole number"),
                                session,
                                None,
                            )
                        }
                    },
                };
                let limit = asked
                    .query("limit")
                    .map(|limit| limit.parse::<i64>().unwrap_or(0));
                crate::workwire::read(&self.hub, &id, after, limit)
            }
            _ => {
                let flag = |name: &str| matches!(asked.query(name), Some("true" | "1"));
                let text = |name: &str| asked.query(name).map(str::to_owned);
                let limit = match asked.query("limit").map(str::parse::<i64>) {
                    None => None,
                    Some(Ok(limit)) => Some(limit),
                    Some(Err(_)) => {
                        return self.refused(
                            400,
                            stdio::wire("invalid_request", "limit is 1 to 100"),
                            "",
                            None,
                        )
                    }
                };
                crate::workwire::list(
                    &self.hub,
                    crate::workwire::ListRequest {
                        directory: text("directory"),
                        adapters: asked
                            .query("adapters")
                            .filter(|adapters| !adapters.is_empty())
                            .map(|adapters| adapters.split(',').map(str::to_owned).collect()),
                        include_closed: Some(flag("include_closed")),
                        include_native: Some(flag("include_native")),
                        limit,
                        cursor: text("cursor"),
                        search: text("search"),
                    },
                )
            }
        };
        match answered {
            Ok(value) => json(200, &value),
            Err(error) => self.refused(work_status(error.code), error, session, None),
        }
    }

    fn shutdown(&self, asked: &Asked, stream: &TcpStream, consumed: &mut bool) -> Answer {
        let body = match self.body(asked, stream, consumed) {
            Ok(body) => body,
            Err((status, error)) => return self.refused(status, error, "", None),
        };
        let text = String::from_utf8_lossy(&body);
        let trimmed = text.trim();
        let mut request = stdio::Request::default();
        if !trimmed.is_empty() {
            match serde_json::value::RawValue::from_string(trimmed.to_owned()) {
                Ok(raw) if trimmed.starts_with('{') => request.request = Some(raw),
                _ => {
                    return self.refused(
                        400,
                        stdio::wire("malformed_json", "the request body is not JSON"),
                        "",
                        None,
                    )
                }
            }
        }
        let mut stopping = self
            .stopping
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let watching = stopping.draining;
        let (answer, finished) = stdio::shutdown(&self.hub, &request, &mut stopping);
        if finished {
            self.finishing.store(true, Ordering::SeqCst);
        } else if stopping.draining && !watching {
            watch(&self.hub, &self.done, self.local);
        }
        match answer {
            Ok(value) => json(200, &value),
            Err(error) => self.refused(status_of(error.code), error, "", None),
        }
    }

    fn events(&self, asked: &Asked, session: &str) -> Answer {
        let refuse = |code: &'static str, message: String| {
            self.refused(status_of(code), stdio::wire(code, message), session, None)
        };
        let Ok(entry) = self.hub.session(&session.into()) else {
            return refuse("unknown_session", format!("no session {:?}", session));
        };
        if entry.is_closed() {
            return refuse("session_closed", "the session is closed".into());
        }
        let queried = asked.query("after").filter(|after| !after.is_empty());
        let cursor = queried
            .map(str::to_owned)
            .or_else(|| asked.header("Last-Event-ID").map(|id| id.trim().to_owned()))
            .unwrap_or_default();
        let mut run = asked.query("run_id").unwrap_or_default().to_owned();
        let subscribed = if cursor.is_empty() {
            if !run.is_empty() {
                return refuse(
                    "invalid_cursor",
                    "run_id names the run a cursor belongs to; it has no meaning without after"
                        .into(),
                );
            }
            if let Some(subscription) = self.take_held(session) {
                return Answer {
                    status: 200,
                    content_type: "text/event-stream",
                    allow: None,
                    body: Vec::new(),
                    events: Some(Events::Live(subscription)),
                    held: None,
                };
            }
            self.hub.subscribe(entry.id())
        } else {
            let position = match cursor.rsplit_once(':').filter(|_| queried.is_none()) {
                Some(("", _)) => "",
                Some((named, position)) => {
                    named.clone_into(&mut run);
                    position
                }
                None => cursor.as_str(),
            };
            let Some(after) = position
                .parse::<u64>()
                .ok()
                .filter(|_| position.bytes().all(|byte| byte.is_ascii_digit()))
            else {
                return refuse(
                    "invalid_cursor",
                    format!("cursor {cursor:?} is not an unsigned sequence"),
                );
            };
            drop(self.take_held(session));
            let run = (!run.is_empty()).then(|| run.as_str().into());
            crate::live::block_on(self.hub.subscribe_after(entry.id(), run, after))
        };
        let events = match subscribed {
            Ok(subscription) => Events::Live(subscription),
            Err(crate::HubError::Adapter(oxap_adapter::Error::ReplayGap(gap))) => Events::Gap(gap),
            Err(err) => {
                let code = match &err {
                    crate::HubError::Adapter(oxap_adapter::Error::SessionClosed)
                    | crate::HubError::SessionClosed(_) => "session_closed",
                    crate::HubError::NoRunToResume => "no_run_to_resume",
                    crate::HubError::Adapter(oxap_adapter::Error::ReplayCursorFuture) => {
                        "replay_cursor_future"
                    }
                    crate::HubError::Adapter(oxap_adapter::Error::RunNotFound) => "run_not_found",
                    crate::HubError::UnknownSession(_) => "unknown_session",
                    _ => "internal",
                };
                return refuse(code, err.to_string());
            }
        };
        Answer {
            status: 200,
            content_type: "text/event-stream",
            allow: None,
            body: Vec::new(),
            events: Some(events),
            held: None,
        }
    }

    fn body(
        &self,
        asked: &Asked,
        stream: &TcpStream,
        consumed: &mut bool,
    ) -> Result<Vec<u8>, (u16, WireError)> {
        if !json_media(asked.header("Content-Type").unwrap_or_default()) {
            return Err((
                415,
                stdio::wire(
                    "unsupported_media_type",
                    "a request with a body declares application/json; the daemon reads no other media type",
                ),
            ));
        }
        let unreadable = || {
            (
                400,
                stdio::wire("request_read", "request body could not be read"),
            )
        };
        let deadline = std::time::Instant::now() + self.header_timeout;
        let mut reading = Reading {
            stream,
            held: asked.rest.clone(),
            at: 0,
            deadline,
        };
        if let Some(coding) = asked.header("Transfer-Encoding") {
            if !coding.trim().eq_ignore_ascii_case("chunked") {
                return Err(unreadable());
            }
            let body = reading.chunked().map_err(|refused| match refused {
                Refused::TooLarge => too_large(),
                Refused::Unreadable => unreadable(),
            })?;
            *consumed = true;
            return Ok(body);
        }
        let length = declared(asked);
        if length > MAX_BODY_BYTES {
            return Err(too_large());
        }
        let body = reading.exact(length as usize).ok_or_else(unreadable)?;
        *consumed = true;
        Ok(body)
    }

    fn refused(
        &self,
        status: u16,
        error: WireError,
        session: &str,
        request: Option<&[u8]>,
    ) -> Answer {
        let next = |kind: &str| {
            let next = self.ids.fetch_add(1, Ordering::SeqCst) + 1;
            format!("oxap-{kind}-{next}")
        };
        let mut payload =
            serde_json::json!({ "error": { "code": error.code, "message": error.message } });
        if let Some(details) = error.details {
            payload["error"]["details"] = details;
        }
        let mut envelope = match oxap_protocol::Envelope::new(
            oxap_protocol::EnvelopeType::ERROR_RESPONSE,
            next("error"),
            &payload,
        ) {
            Ok(envelope) => envelope,
            Err(_) => return plain(500, "oxap: internal error\n"),
        };
        let named = request
            .and_then(|request| serde_json::from_slice::<Value>(request).ok())
            .unwrap_or(Value::Null);
        let text = |key: &str| named[key].as_str().filter(|value| !value.is_empty());
        envelope.in_reply_to = Some(
            text("id")
                .map_or_else(|| next("request"), str::to_owned)
                .into(),
        );
        envelope.session_id = text("session_id")
            .or((!session.is_empty()).then_some(session))
            .map(Into::into);
        envelope.run_id = text("run_id")
            .or_else(|| {
                named["payload"]["run_id"]
                    .as_str()
                    .filter(|run| !run.is_empty())
            })
            .map(Into::into);
        match serde_json::to_value(&envelope) {
            Ok(value) => json(status, &value),
            Err(_) => plain(500, "oxap: internal error\n"),
        }
    }
}

fn work_status(code: &str) -> u16 {
    match code {
        "unknown_adapter" | "unknown_session" | "run_not_found" => 404,
        "session_closed" | "session_exists" | "run_terminal" | "stale_capabilities"
        | "run_active" => 409,
        "unsupported_feature"
        | "capability_degraded"
        | "scope_mismatch"
        | "request_cancelled"
        | "invalid_submission"
        | "model_not_found"
        | "malformed_json"
        | "invalid_request"
        | "invalid_payload"
        | "invalid_cursor" => 400,
        _ => 500,
    }
}

pub(crate) fn status_of(code: &str) -> u16 {
    match code {
        "unknown_session" | "unknown_adapter" | "run_not_found" => 404,
        "session_closed"
        | "run_active"
        | "session_exists"
        | "run_terminal"
        | "stale_capabilities"
        | "resolution_rejected"
        | "no_run_to_resume" => 409,
        "open_failed" | "tools_failed" | "skills_failed" => 502,
        "internal" | "probe_failed" | "state_failed" | "history_failed" => 500,
        _ => 400,
    }
}

fn plain(status: u16, body: &str) -> Answer {
    Answer {
        status,
        content_type: "text/plain; charset=utf-8",
        allow: None,
        body: body.as_bytes().to_vec(),
        events: None,
        held: None,
    }
}

fn json(status: u16, value: &Value) -> Answer {
    Answer {
        status,
        content_type: "application/json",
        allow: None,
        body: serde_json::to_vec(value).unwrap_or_default(),
        events: None,
        held: None,
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        502 => "Bad Gateway",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        415 => "Unsupported Media Type",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    }
}

fn signal(mut stream: &TcpStream, event: &str, data: &Value) -> std::io::Result<()> {
    let line = format!("event: {event}\ndata: {}\n\n", serde_json::to_string(data)?);
    stream.write_all(line.as_bytes())?;
    stream.flush()
}

fn event_id(run: Option<&oxap_protocol::RunId>, sequence: u64) -> Option<String> {
    match run.map(oxap_protocol::RunId::as_str) {
        Some(run) if run.contains(['\r', '\n', '\0']) => None,
        Some(run) if !run.is_empty() => Some(format!("{run}:{sequence}")),
        _ => Some(sequence.to_string()),
    }
}

fn stream_events(
    mut stream: &TcpStream,
    events: Events,
    with_body: bool,
    keepalive: std::time::Duration,
) -> std::io::Result<()> {
    stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
    )?;
    stream.flush()?;
    if !with_body {
        return Ok(());
    }
    let mut subscription = match events {
        Events::Gap(gap) => {
            return signal(
                stream,
                "oxap-replay-gap",
                &serde_json::json!({
                    "requested_after": gap.requested_after,
                    "oldest_available": gap.oldest_available,
                    "latest_available": gap.latest_available,
                    "message": "requested replay cursor is no longer retained; reconnect with a cursor at or after oldest_available - 1",
                }),
            )
        }
        Events::Live(subscription) => subscription,
    };
    if let Some((run, joined)) = subscription.joined_at() {
        signal(
            stream,
            "oxap-subscribed",
            &serde_json::json!({
                "run_id": run.as_str(),
                "joined_after": joined,
                "message": "the subscription begins after this sequence; resubscribe with a cursor at or before it to replay what preceded this point",
            }),
        )?;
    }
    let canceller = subscription.canceller();
    let watched = stream.try_clone()?;
    let _closing = Closing(stream);
    std::thread::spawn(move || {
        let _ = watched.set_read_timeout(None);
        let mut sink = [0u8; 512];
        loop {
            match (&watched).read(&mut sink) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
        canceller.cancel();
    });
    loop {
        let next = crate::live::block_on_within(
            std::future::poll_fn(|context| {
                futures_core::Stream::poll_next(std::pin::Pin::new(&mut subscription), context)
            }),
            keepalive,
        );
        let Some(next) = next else {
            stream.write_all(b": keepalive\n\n")?;
            stream.flush()?;
            continue;
        };
        match next {
            Some(Ok(envelope)) => {
                let mut frame = String::new();
                let id = envelope
                    .sequence
                    .filter(|_| envelope.run_id.is_some())
                    .and_then(|sequence| event_id(envelope.run_id.as_ref(), sequence));
                if let Some(id) = id {
                    frame.push_str(&format!("id: {id}\n"));
                }
                frame.push_str(&format!("data: {}\n\n", serde_json::to_string(&envelope)?));
                stream.write_all(frame.as_bytes())?;
                stream.flush()?;
            }
            Some(Err(crate::HubError::Overflow {
                run_id,
                last_sequence,
            })) => {
                return signal(
                    stream,
                    "oxap-overflow",
                    &serde_json::json!({
                        "run_id": run_id.as_str(),
                        "last_sequence": last_sequence,
                        "message": "event stream consumer fell behind; reconnect with a cursor after this sequence",
                    }),
                )
            }
            _ => return Ok(()),
        }
    }
}

fn respond(mut stream: &TcpStream, answer: &Answer, with_body: bool) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {} {}\r\n", answer.status, reason(answer.status));
    if !answer.content_type.is_empty() {
        head.push_str(&format!("Content-Type: {}\r\n", answer.content_type));
    }
    if answer.status != 204 {
        head.push_str(&format!("Content-Length: {}\r\n", answer.body.len()));
    }
    head.push_str("Connection: close\r\n");
    if let Some(allow) = answer.allow {
        head.push_str(&format!("Allow: {allow}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    if with_body {
        stream.write_all(&answer.body)?;
    }
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::{accepted, event_id, Accept};
    use std::io::{Error, ErrorKind};

    #[test]
    fn an_event_id_names_its_run_only_when_it_has_one() {
        assert_eq!(event_id(Some(&"run-1".into()), 3).unwrap(), "run-1:3");
        assert_eq!(event_id(Some(&"".into()), 3).unwrap(), "3");
        assert_eq!(event_id(None, 3).unwrap(), "3");
        for forged in ["a\ndata: x", "a\rb", "a\0b"] {
            assert_eq!(event_id(Some(&forged.into()), 3), None);
        }
    }

    #[test]
    fn a_refusal_carries_the_status_go_answers_it_with() {
        for (code, status) in [
            ("unknown_session", 404),
            ("no_run_to_resume", 409),
            ("open_failed", 502),
            ("tools_failed", 502),
            ("resolution_rejected", 409),
            ("probe_failed", 500),
            ("invalid_request", 400),
        ] {
            assert_eq!(super::status_of(code), status, "{code}");
        }
        assert_eq!(super::reason(502), "Bad Gateway");
    }

    #[test]
    fn an_accept_a_peer_aborted_is_served_past_and_only_a_listener_failure_stops() {
        for kind in [
            ErrorKind::ConnectionAborted,
            ErrorKind::ConnectionReset,
            ErrorKind::Interrupted,
        ] {
            assert_eq!(accepted(&Error::from(kind)), Accept::Again, "{kind:?}");
        }
        assert_eq!(accepted(&Error::from_raw_os_error(24)), Accept::Later);
        assert_eq!(
            accepted(&Error::from(ErrorKind::InvalidInput)),
            Accept::Stop
        );
    }
}
