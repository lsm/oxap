use std::collections::BTreeMap;
use std::fmt;

use oxap_protocol::{CapabilityDescriptor, Envelope, EnvelopeType, ErrorResponse};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug)]
pub enum Error {
    Server(Box<ServerError>),
    Transport(String),
    Protocol(String),
}

impl Error {
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Server(server) if !server.code.is_empty() => Some(&server.code),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Server(server) if server.code.is_empty() => write!(
                f,
                "client: server error (status {}): {}",
                server.status, server.message
            ),
            Self::Server(server) => write!(
                f,
                "client: server error {} (status {}): {}",
                server.code, server.status, server.message
            ),
            Self::Transport(text) | Self::Protocol(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Debug, Default)]
pub struct ServerError {
    pub status: u16,
    pub code: String,
    pub message: String,
    pub envelope: Option<Envelope>,
    pub details: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AdapterInfo {
    pub name: String,
    pub capability_revision: String,
    pub capabilities: Option<CapabilityDescriptor>,
    pub error: String,
}

#[derive(Clone, Debug, Default)]
pub struct Capabilities {
    pub revision: String,
    pub descriptor: CapabilityDescriptor,
}

pub struct AgentServiceClient {
    base: String,
    http: Client,
}

impl AgentServiceClient {
    pub fn new(addr: &str) -> Result<Self, Error> {
        let http = Client::builder()
            .timeout(None)
            .no_proxy()
            .build()
            .map_err(|err| Error::Transport(format!("client: build HTTP client: {err}")))?;
        let base = if addr.contains("://") {
            addr.to_owned()
        } else {
            format!("http://{addr}")
        };
        Ok(Self { base, http })
    }

    pub fn adapters(&self) -> Result<Vec<AdapterInfo>, Error> {
        #[derive(Deserialize)]
        struct Listing {
            #[serde(default)]
            adapters: Vec<AdapterInfo>,
        }
        let (status, body) = self.get("/adapters", "list adapters", None)?;
        status_error(status, &body)?;
        let listing: Listing = serde_json::from_slice(&body)
            .map_err(|err| Error::Protocol(format!("client: decode adapter listing: {err}")))?;
        Ok(listing.adapters)
    }

    pub fn capabilities(&self, adapter: &str) -> Result<Capabilities, Error> {
        let path = format!("/adapters/{}/capabilities", path_escape(adapter));
        let envelope = self.exchange(&path, EnvelopeType::CAPABILITIES_RESPONSE)?;
        let descriptor = envelope
            .decode_payload()
            .map_err(|err| Error::Protocol(format!("client: {err}")))?;
        Ok(Capabilities {
            revision: envelope.capability_revision.unwrap_or_default(),
            descriptor,
        })
    }

    fn get(&self, path: &str, what: &str, accept: Option<&str>) -> Result<(u16, Vec<u8>), Error> {
        let mut request = self.http.get(self.url(path));
        if let Some(accept) = accept {
            request = request.header("Accept", accept);
        }
        let response = request
            .send()
            .map_err(|err| Error::Transport(format!("client: {what}: {err}")))?;
        let status = response.status().as_u16();
        let body = response
            .bytes()
            .map_err(|err| Error::Transport(format!("client: read {what} response: {err}")))?;
        Ok((status, body.to_vec()))
    }

    fn exchange(&self, path: &str, want: EnvelopeType) -> Result<Envelope, Error> {
        let what = format!("GET {path}");
        let (status, raw) = self.get(path, &what, Some("application/json"))?;
        if status == 204 {
            return Err(Error::Protocol(format!(
                "client: {path} returned no content where {want} was expected"
            )));
        }
        status_error(status, &raw)?;
        let envelope = Envelope::parse(&raw).map_err(|err| {
            Error::Protocol(format!("client: decode {path} response envelope: {err}"))
        })?;
        if envelope.envelope_type != want {
            return Err(Error::Protocol(format!(
                "client: {path} returned {}, want {want}",
                envelope.envelope_type
            )));
        }
        Ok(envelope)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base.trim_end_matches('/'))
    }
}

fn status_error(status: u16, body: &[u8]) -> Result<(), Error> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    let mut server = ServerError {
        status,
        message: String::from_utf8_lossy(body).trim().to_owned(),
        ..ServerError::default()
    };
    if let Ok(envelope) = Envelope::parse(body) {
        if envelope.envelope_type == EnvelopeType::ERROR_RESPONSE {
            server.message.clear();
            if let Ok(payload) = envelope.decode_payload::<ErrorResponse>() {
                server.code = payload.error.code;
                server.message = payload.error.message;
                server.details = payload.error.details;
            }
            server.envelope = Some(envelope);
        }
    }
    if server.message.chars().count() > 300 {
        server.message = server.message.chars().take(300).collect::<String>() + "…";
    }
    Err(Error::Server(Box::new(server)))
}

fn path_escape(segment: &str) -> String {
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
