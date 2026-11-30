use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine;
use oxap_adapter::gojson::{go_marshal, structure};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::native::{
    self, decode_api_error, decode_strict, Admitted, ModelRef, PromptRequest, SessionInfo,
};
use crate::sse::DEFAULT_FRAME_LIMIT;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Closed,
    Subscription(String),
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
        })
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    fn send(
        &self,
        method: &str,
        target: &str,
        body: Option<&str>,
    ) -> Result<(u16, Vec<u8>), Error> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(Error::Closed);
        }
        let mut stream = TcpStream::connect(&self.address).map_err(io_error)?;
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
        let mut head = format!("{method} {}{target}{query}{extra} HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nConnection: close\r\n", self.base, self.authority);
        if body.is_some() {
            head.push_str("Content-Type: application/json\r\n");
        }
        if let Some(authorization) = &self.authorization {
            head.push_str(&format!("Authorization: {authorization}\r\n"));
        }
        let body = body.unwrap_or_default();
        head.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
        stream.write_all(head.as_bytes()).map_err(io_error)?;
        let mut reader = BufReader::new(stream);
        let mut raw = Vec::new();
        while !raw.ends_with(b"\r\n\r\n") {
            if reader.read_until(b'\n', &mut raw).map_err(io_error)? == 0 || raw.len() > 1 << 16 {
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
        let limit = self.frame as u64 + 1;
        let mut payload = Vec::new();
        if header("transfer-encoding").is_some_and(|coding| coding.eq_ignore_ascii_case("chunked"))
        {
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).map_err(io_error)?;
                let size = usize::from_str_radix(line.trim().split(';').next().unwrap_or(""), 16)
                    .map_err(|_| Error::Http("opencode httpapi: malformed chunk".into()))?;
                if size == 0 {
                    break;
                }
                (&mut reader)
                    .take((size as u64).min(limit - payload.len() as u64))
                    .read_to_end(&mut payload)
                    .map_err(io_error)?;
                if payload.len() as u64 >= limit {
                    break;
                }
                reader.read_line(&mut line).map_err(io_error)?;
            }
        } else {
            let length = header("content-length")
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(u64::MAX);
            reader
                .take(length.min(limit))
                .read_to_end(&mut payload)
                .map_err(io_error)?;
        }
        Ok((status, payload))
    }

    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<String>,
    ) -> Result<Option<Vec<u8>>, Error> {
        let (status, payload) = self.send(method, path, body.as_deref())?;
        if status == 204 {
            return Ok(None);
        }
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
        Ok(admitted)
    }
}

fn encode<T: Serialize>(value: &T) -> String {
    go_marshal(&serde_json::to_string(value).unwrap_or_default())
}
