use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use base64::Engine;
use oxap_adapter::gojson::{go_marshal, structure};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::native::{
    self, decode_api_error, decode_strict, Admitted, Event, ModelRef, PromptRequest, SessionInfo,
};
use crate::sse::{self, SseDecoder, SseEvent, DEFAULT_FRAME_LIMIT};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Closed,
    Subscription(String),
    ForeignAdmission { expected: String, actual: String },
    Native(native::Error),
    Http(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed => f.write_str("opencode httpapi: client closed"),
            Self::Subscription(detail) => {
                write!(f, "opencode httpapi: subscription failed: {detail}")
            }
            Self::ForeignAdmission { expected, actual } => write!(
                f, "opencode httpapi: subscription failed: server admitted {actual} for request {expected}"
            ),
            Self::Native(error) => error.fmt(f),
            Self::Http(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for Error {}

impl From<native::Error> for Error {
    fn from(error: native::Error) -> Self {
        Self::Native(error)
    }
}

fn io_error(error: std::io::Error) -> Error {
    Error::Http(error.to_string())
}

fn readiness_error(error: Error) -> Error {
    Error::Subscription(format!(
        "event stream failed before server.connected: {error}"
    ))
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub username: String,
    pub password: String,
    pub frame_limit: usize,
}

#[derive(Debug)]
pub struct Client {
    authority: String,
    address: String,
    base: String,
    query: String,
    authorization: Option<String>,
    frame: usize,
    closed: AtomicBool,
    request_timeout: Option<Duration>,
}

pub fn path_escape(segment: &str) -> String {
    let mut escaped = String::new();
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~$&+:=@".contains(&byte) {
            escaped.push(byte as char);
        } else {
            escaped.push_str(&format!("%{byte:02X}"));
        }
    }
    escaped
}

fn session_path(session: &str, rest: &str) -> String {
    format!("/api/session/{}{rest}", path_escape(session))
}

#[derive(Serialize)]
struct CreateBody<'a> {
    #[serde(skip_serializing_if = "str::is_empty")]
    agent: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a ModelRef>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, bound = "T: Default + DeserializeOwned")]
struct Data<T> {
    #[serde(default, deserialize_with = "structure")]
    data: T,
}

#[derive(Clone, Debug, Default)]
pub struct CreateSessionRequest {
    pub id: String,
    pub agent: String,
    pub model: Option<ModelRef>,
}

impl Client {
    pub fn new(endpoint: &str, options: Options) -> Result<Self, Error> {
        let rest = endpoint
            .strip_prefix("http://")
            .ok_or_else(|| Error::Http("opencode httpapi: endpoint must be http".into()))?;
        let rest = rest.split('#').next().unwrap_or_default();
        let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, base) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        if authority.is_empty() {
            return Err(Error::Http(format!(
                "opencode httpapi: invalid endpoint: {endpoint}"
            )));
        }
        let authorization = (!options.password.is_empty()).then(|| {
            let pair = format!("{}:{}", options.username, options.password);
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(pair)
            )
        });
        let mut segments: Vec<&str> = Vec::new();
        for segment in base.split('/') {
            match segment {
                "" | "." => {}
                ".." => {
                    segments.pop();
                }
                other => segments.push(other),
            }
        }
        let ported = authority
            .rsplit(']')
            .next()
            .unwrap_or_default()
            .contains(':');
        Ok(Self {
            authority: authority.to_owned(),
            address: if ported {
                authority.to_owned()
            } else {
                format!("{authority}:80")
            },
            base: segments
                .iter()
                .map(|segment| format!("/{segment}"))
                .collect(),
            query: query.to_owned(),
            authorization,
            frame: if options.frame_limit == 0 {
                DEFAULT_FRAME_LIMIT
            } else {
                options.frame_limit
            },
            closed: AtomicBool::new(false),
            request_timeout: None,
        })
    }

    pub(crate) fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = Some(timeout);
        self
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    fn open_response(
        &self,
        method: &str,
        target: &str,
        body: Option<&str>,
        accept: &str,
        socket_limit: SocketLimit,
    ) -> Result<(u16, ResponseBody), Error> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(Error::Closed);
        }
        let stream = socket_limit.connect(&self.address).map_err(io_error)?;
        if let SocketLimit::ReadIdle(timeout) = socket_limit {
            stream.set_read_timeout(Some(timeout)).map_err(io_error)?;
        }
        let query = if target.contains('?') || self.query.is_empty() {
            ""
        } else {
            "?"
        };
        let extra = if query.is_empty() {
            ""
        } else {
            self.query.as_str()
        };
        let mut head = format!("{method} {}{target}{query}{extra} HTTP/1.1\r\nHost: {}\r\nAccept: {accept}\r\nConnection: close\r\n", self.base, self.authority);
        if body.is_some() {
            head.push_str("Content-Type: application/json\r\n");
        }
        if let Some(authorization) = &self.authorization {
            head.push_str(&format!("Authorization: {authorization}\r\n"));
        }
        let body = body.unwrap_or_default();
        head.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
        let connection = Arc::new(Connection {
            stream,
            closed: AtomicBool::new(false),
        });
        let mut socket = ResponseSocket {
            connection,
            socket_limit,
        };
        socket.write_all(head.as_bytes()).map_err(io_error)?;
        let mut reader = BufReader::new(socket);
        let mut raw = Vec::new();
        while !raw.ends_with(b"\r\n\r\n") {
            let available = (1 << 16) - raw.len() as u64;
            if (&mut reader)
                .take(available)
                .read_until(b'\n', &mut raw)
                .map_err(io_error)?
                == 0
            {
                return Err(Error::Http(
                    "opencode httpapi: malformed response head".into(),
                ));
            }
        }
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut response = httparse::Response::new(&mut headers);
        let status = match response.parse(&raw) {
            Ok(httparse::Status::Complete(_)) => response.code.unwrap_or_default(),
            _ => {
                return Err(Error::Http(
                    "opencode httpapi: malformed response head".into(),
                ))
            }
        };
        let header = |name: &str| {
            response
                .headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case(name))
                .map(|h| String::from_utf8_lossy(h.value).trim().to_owned())
        };
        let framing = if header("transfer-encoding")
            .is_some_and(|coding| coding.eq_ignore_ascii_case("chunked"))
        {
            Framing::Chunked(None)
        } else if let Some(length) = header("content-length").and_then(|value| value.parse().ok()) {
            Framing::Length(length)
        } else {
            Framing::UntilClose
        };
        Ok((status, ResponseBody { reader, framing }))
    }

    pub fn event_stream(&self, read_timeout: Duration) -> Result<EventStream, Error> {
        self.open_event_stream(SocketLimit::ReadIdle(read_timeout))
    }

    pub fn subscribe(
        &self,
        session_id: &str,
        readiness_timeout: Duration,
    ) -> Result<Subscription, Error> {
        let deadline = Instant::now()
            .checked_add(readiness_timeout)
            .ok_or_else(|| Error::Subscription("invalid readiness timeout".into()))?;
        let stream = self
            .open_event_stream(SocketLimit::Deadline(deadline))
            .map_err(|error| match error {
                Error::Http(_) => readiness_error(error),
                other => other,
            })?;
        Subscription {
            stream: Some(stream),
            session_id: session_id.to_owned(),
            pending: VecDeque::new(),
            last_seq: -1,
        }
        .await_connected()
    }

    fn open_event_stream(&self, socket_limit: SocketLimit) -> Result<EventStream, Error> {
        let (status, body) =
            self.open_response("GET", "/api/event", None, "text/event-stream", socket_limit)?;
        if status != 200 {
            let mut payload = Vec::new();
            let _ = body.take(1 << 20).read_to_end(&mut payload);
            return Err(native::Error::Api(decode_api_error(status, &payload)).into());
        }
        Ok(EventStream {
            decoder: SseDecoder::new(BufReader::new(body), self.frame),
        })
    }

    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<String>,
    ) -> Result<Option<Vec<u8>>, Error> {
        let limit = match self.request_timeout {
            Some(timeout) => SocketLimit::Deadline(
                Instant::now()
                    .checked_add(timeout)
                    .ok_or_else(|| Error::Http("invalid request timeout".into()))?,
            ),
            None => SocketLimit::None,
        };
        let (status, response) =
            self.open_response(method, path, body.as_deref(), "application/json", limit)?;
        if status == 204 {
            return Ok(None);
        }
        let mut payload = Vec::new();
        response
            .take((self.frame as u64).saturating_add(1))
            .read_to_end(&mut payload)
            .map_err(io_error)?;
        if payload.len() > self.frame {
            return Err(Error::Http(format!(
                "opencode httpapi: {path} response exceeds {} bytes",
                self.frame
            )));
        }
        if !(200..300).contains(&status) {
            return Err(native::Error::Api(decode_api_error(status, &payload)).into());
        }
        Ok(Some(payload))
    }

    fn fetch<T: DeserializeOwned>(
        &self,
        method: &str,
        path: &str,
        body: Option<String>,
    ) -> Result<T, Error> {
        let payload = self
            .call(method, path, body)?
            .ok_or_else(|| Error::Http(format!("opencode httpapi: unexpected 204 for {path}")))?;
        decode_strict(&String::from_utf8_lossy(&payload)).map_err(|detail| {
            Error::Http(format!(
                "opencode httpapi: decode {path} response: {detail}"
            ))
        })
    }

    pub fn create_session(&self, request: &CreateSessionRequest) -> Result<SessionInfo, Error> {
        let body = CreateBody {
            agent: &request.agent,
            id: &request.id,
            model: request.model.as_ref(),
        };
        let info = self
            .fetch::<Data<SessionInfo>>("POST", "/api/session", Some(encode(&body)))?
            .data;
        info.validate()?;
        Ok(info)
    }

    pub fn session(&self, session: &str) -> Result<SessionInfo, Error> {
        let info = self
            .fetch::<Data<SessionInfo>>("GET", &session_path(session, ""), None)?
            .data;
        info.validate()?;
        if info.id != session {
            return Err(Error::Subscription(format!(
                "session record for foreign session {}",
                info.id
            )));
        }
        Ok(info)
    }

    pub fn prompt(&self, session: &str, request: &PromptRequest) -> Result<Admitted, Error> {
        let admitted = self
            .fetch::<Data<Admitted>>(
                "POST",
                &session_path(session, "/prompt"),
                Some(encode(request)),
            )?
            .data;
        admitted.validate()?;
        if admitted.session_id != session {
            return Err(Error::Subscription(format!(
                "admitted receipt for foreign session {}",
                admitted.session_id
            )));
        }
        if !request.id.is_empty() && admitted.id != request.id {
            return Err(Error::ForeignAdmission {
                expected: request.id.clone(),
                actual: admitted.id,
            });
        }
        Ok(admitted)
    }
}

pub struct EventStream {
    decoder: SseDecoder<BufReader<ResponseBody>>,
}

impl EventStream {
    pub fn next_frame(&mut self) -> Result<SseEvent, sse::Error> {
        self.decoder.decode()
    }

    fn socket(&mut self) -> &mut ResponseSocket {
        self.decoder.reader_mut().get_mut().reader.get_mut()
    }

    fn clear_socket_limit(&mut self) -> Result<(), Error> {
        let socket = self.socket();
        socket
            .connection
            .stream
            .set_read_timeout(None)
            .map_err(io_error)?;
        socket.socket_limit = SocketLimit::None;
        Ok(())
    }

    fn is_closed(&mut self) -> bool {
        self.socket().connection.closed.load(Ordering::Acquire)
    }
}

pub struct Subscription {
    stream: Option<EventStream>,
    session_id: String,
    pending: VecDeque<Event>,
    last_seq: i64,
}

pub struct SubscriptionClose {
    connection: Weak<Connection>,
}

impl SubscriptionClose {
    pub fn close(&self) -> Result<(), Error> {
        let Some(connection) = self.connection.upgrade() else {
            return Ok(());
        };
        if connection.closed.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        match connection.stream.shutdown(Shutdown::Both) {
            Err(error) if error.kind() == io::ErrorKind::NotConnected => Ok(()),
            result => result.map_err(io_error),
        }
    }
}

const PRE_CONNECT_CAPACITY: usize = 256;

enum Observation {
    Connected,
    Session(Event),
    Ignored,
}

impl Subscription {
    fn await_connected(mut self) -> Result<Self, Error> {
        loop {
            let observation = self.observe().map_err(readiness_error)?;
            match observation {
                Observation::Connected => {
                    self.stream
                        .as_mut()
                        .ok_or(Error::Closed)?
                        .clear_socket_limit()?;
                    return Ok(self);
                }
                Observation::Session(event) => {
                    if self.pending.len() == PRE_CONNECT_CAPACITY {
                        return Err(Error::Subscription(
                            "too many events before server.connected".into(),
                        ));
                    }
                    self.pending.push_back(event);
                }
                Observation::Ignored => {}
            }
        }
    }

    pub fn close_handle(&mut self) -> Result<SubscriptionClose, Error> {
        let stream = self.stream.as_mut().ok_or(Error::Closed)?;
        Ok(SubscriptionClose {
            connection: Arc::downgrade(&stream.socket().connection),
        })
    }

    pub fn next_event(&mut self) -> Result<Event, Error> {
        if self.stream.as_mut().is_none_or(EventStream::is_closed) {
            self.stream = None;
            self.pending.clear();
            return Err(Error::Closed);
        }
        if let Some(event) = self.pending.pop_front() {
            return Ok(event);
        }
        loop {
            match self.observe() {
                Ok(Observation::Session(event)) => return Ok(event),
                Ok(_) => {}
                Err(error) => {
                    self.stream = None;
                    return Err(error);
                }
            }
        }
    }

    fn observe(&mut self) -> Result<Observation, Error> {
        let stream = self.stream.as_mut().ok_or(Error::Closed)?;
        let frame = stream.next_frame();
        if stream.is_closed() {
            return Err(Error::Closed);
        }
        let frame = frame.map_err(|error| Error::Subscription(error.to_string()))?;
        if !frame.name.is_empty() && frame.name != "message" {
            return Err(Error::Subscription(format!(
                "unexpected SSE event name {:?}",
                frame.name
            )));
        }
        let Some(event) = native::decode_session_event(&frame.data, &self.session_id)? else {
            return Ok(Observation::Ignored);
        };
        if event.kind == "server.connected" {
            return Ok(Observation::Connected);
        }
        if event.session_id.is_empty() {
            return Ok(Observation::Ignored);
        }
        if let Some(position) = &event.durable {
            if position.seq <= self.last_seq {
                return Err(Error::Subscription(format!(
                    "non-increasing durable sequence {} after {}",
                    position.seq, self.last_seq
                )));
            }
            self.last_seq = position.seq;
        }
        Ok(Observation::Session(event))
    }
}

#[derive(Clone, Copy)]
enum SocketLimit {
    None,
    ReadIdle(Duration),
    Deadline(Instant),
}

impl SocketLimit {
    fn connect(self, address: &str) -> io::Result<TcpStream> {
        let Self::Deadline(deadline) = self else {
            return TcpStream::connect(address);
        };
        remaining(deadline)?;
        let mut error = io::Error::new(io::ErrorKind::InvalidInput, "no OpenCode socket address");
        for address in address.to_socket_addrs()? {
            match TcpStream::connect_timeout(&address, remaining(deadline)?) {
                Ok(stream) => return Ok(stream),
                Err(failure) => error = failure,
            }
        }
        Err(error)
    }
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    let timeout = deadline.saturating_duration_since(Instant::now());
    if timeout.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "request deadline reached",
        ));
    }
    Ok(timeout)
}

struct Connection {
    stream: TcpStream,
    closed: AtomicBool,
}

struct ResponseSocket {
    connection: Arc<Connection>,
    socket_limit: SocketLimit,
}

impl Read for ResponseSocket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut stream = &self.connection.stream;
        if let SocketLimit::Deadline(deadline) = self.socket_limit {
            stream.set_read_timeout(Some(remaining(deadline)?))?;
        }
        stream.read(buf)
    }
}

impl Write for ResponseSocket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut stream = &self.connection.stream;
        if let SocketLimit::Deadline(deadline) = self.socket_limit {
            stream.set_write_timeout(Some(remaining(deadline)?))?;
        }
        stream.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.connection.stream).flush()
    }
}

struct ResponseBody {
    reader: BufReader<ResponseSocket>,
    framing: Framing,
}

enum Framing {
    UntilClose,
    Length(u64),
    Chunked(Option<u64>),
    End,
}

impl Read for ResponseBody {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        match &mut self.framing {
            Framing::End | Framing::Length(0) => Ok(0),
            Framing::UntilClose => self.reader.read(buf),
            Framing::Length(remaining) => read_part(&mut self.reader, buf, remaining),
            Framing::Chunked(remaining) => {
                if let Some(0) = remaining {
                    let mut end = [0; 2];
                    self.reader.read_exact(&mut end)?;
                    if end != *b"\r\n" {
                        return Err(malformed_chunk());
                    }
                }
                let remaining = match remaining {
                    Some(size) if *size > 0 => size,
                    _ => remaining.insert(chunk_size(&mut self.reader)?),
                };
                if *remaining == 0 {
                    self.framing = Framing::End;
                    return Ok(0);
                }
                read_part(&mut self.reader, buf, remaining)
            }
        }
    }
}

fn read_part(reader: &mut impl Read, buf: &mut [u8], remaining: &mut u64) -> io::Result<usize> {
    let limit = (*remaining).min(buf.len() as u64) as usize;
    let count = reader.read(&mut buf[..limit])?;
    if count == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "truncated HTTP body",
        ));
    }
    *remaining -= count as u64;
    Ok(count)
}

fn chunk_size(reader: &mut impl BufRead) -> io::Result<u64> {
    let mut line = String::new();
    reader.take(4096).read_line(&mut line)?;
    let line = line.strip_suffix("\r\n").ok_or_else(malformed_chunk)?;
    let size = line.split(';').next().unwrap_or_default();
    u64::from_str_radix(size.trim(), 16).map_err(|_| malformed_chunk())
}

fn malformed_chunk() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "opencode httpapi: malformed chunk",
    )
}

fn encode<T: Serialize>(value: &T) -> String {
    go_marshal(&serde_json::to_string(value).unwrap_or_default())
}
