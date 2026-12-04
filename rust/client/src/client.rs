use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use oxap_protocol::{
    CapabilityDescriptor, Envelope, EnvelopeId, EnvelopeType, ErrorResponse, InteractionId,
    MessageSubmitRequest, MessageSubmitResponse, ModelsResponse, ParticipantId,
    PermissionResolveRequest, PermissionResolveResponse, RunCancelRequest, RunCancelResponse,
    RunCompletedPayload, RunId, SessionId, SessionOpenRequest, SessionOpenResponse, SessionState,
    ToolsListResponse, UserInputResolveRequest, UserInputResolveResponse,
};
use oxap_validation::Validator;
use reqwest::blocking::{Client, RequestBuilder};
use reqwest::Method;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

use crate::events::{Steers, StreamError};

#[derive(Debug)]
pub enum Error {
    Server(Box<ServerError>),
    Transport(String),
    Protocol(String),
    Stream(StreamError),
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
            Self::Stream(err) => err.fmt(f),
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

pub const DEFAULT_PARTICIPANT: &str = "user";

#[derive(Clone, Debug, Default)]
pub struct ToolCatalog {
    pub revision: String,
    pub tools: ToolsListResponse,
}

#[derive(Clone, Debug, Default)]
pub struct ModelCatalog {
    pub revision: String,
    pub models: ModelsResponse,
}

#[derive(Clone)]
pub struct Session {
    client: AgentServiceClient,
    id: SessionId,
    adapter: String,
    pub(crate) steers: Arc<Steers>,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("id", &self.id)
            .field("adapter", &self.adapter)
            .finish_non_exhaustive()
    }
}

impl Session {
    pub fn id(&self) -> &SessionId {
        &self.id
    }

    pub fn adapter(&self) -> &str {
        &self.adapter
    }

    pub(crate) fn client(&self) -> &AgentServiceClient {
        &self.client
    }

    pub fn submit(&self, request: MessageSubmitRequest) -> Result<MessageSubmitResponse, Error> {
        self.submit_as(request, None)
    }

    pub fn submit_with_envelope_id(
        &self,
        request: MessageSubmitRequest,
        id: EnvelopeId,
    ) -> Result<MessageSubmitResponse, Error> {
        self.submit_as(request, Some(id))
    }

    fn submit_as(
        &self,
        mut request: MessageSubmitRequest,
        id: Option<EnvelopeId>,
    ) -> Result<MessageSubmitResponse, Error> {
        self.scope(&mut request.session_id)?;
        let mut envelope = self
            .client
            .envelope(EnvelopeType::SESSION_MESSAGE_SUBMIT_REQUEST, &request)?;
        if let Some(id) = id {
            envelope.id = id;
        }
        envelope.session_id = Some(self.id.clone());
        self.steers.begin(envelope.id.as_str());
        let admitted = self.admit(&envelope);
        self.steers.end(envelope.id.as_str());
        admitted
    }

    fn admit(&self, envelope: &Envelope) -> Result<MessageSubmitResponse, Error> {
        let path = self.path("/submit");
        let response = self.client.exchange(
            Method::POST,
            &path,
            Some(envelope),
            EnvelopeType::SESSION_MESSAGE_SUBMIT_RESPONSE,
        )?;
        let admission: MessageSubmitResponse = decode(&response)?;
        let run = admission.run_id.as_ref().map_or("", |id| id.as_str());
        self.bind(&path, &response, admission.session_id.as_str(), run)?;
        Ok(admission)
    }

    pub fn cancel(&self, run_id: RunId) -> Result<RunCancelResponse, Error> {
        let payload = RunCancelRequest {
            session_id: self.id.clone(),
            run_id: run_id.clone(),
            ..RunCancelRequest::default()
        };
        let mut envelope = self
            .client
            .envelope(EnvelopeType::RUN_CANCEL_REQUEST, &payload)?;
        envelope.session_id = Some(self.id.clone());
        envelope.run_id = Some(run_id);
        let path = self.path("/cancel");
        let response = self.client.exchange(
            Method::POST,
            &path,
            Some(&envelope),
            EnvelopeType::RUN_CANCEL_RESPONSE,
        )?;
        let ack: RunCancelResponse = decode(&response)?;
        self.bind(
            &path,
            &response,
            ack.session_id.as_str(),
            ack.run_id.as_str(),
        )?;
        Ok(ack)
    }

    pub fn tools(&self, allow_degraded: &[&str]) -> Result<ToolCatalog, Error> {
        let path = self.path("/tools");
        let (response, revision) = self.catalog(
            &path,
            allow_degraded,
            EnvelopeType::ACTION_TOOLS_LIST_RESPONSE,
        )?;
        let tools: ToolsListResponse = decode(&response)?;
        let scope = tools.session_id.as_ref().map_or("", |id| id.as_str());
        self.bind(&path, &response, scope, "")?;
        Ok(ToolCatalog { revision, tools })
    }

    pub fn models(&self, allow_degraded: &[&str]) -> Result<ModelCatalog, Error> {
        let path = self.path("/models");
        let (response, revision) =
            self.catalog(&path, allow_degraded, EnvelopeType::MODELS_RESPONSE)?;
        let models: ModelsResponse = decode(&response)?;
        self.bind(&path, &response, models.session_id.as_str(), "")?;
        Ok(ModelCatalog { revision, models })
    }

    pub fn resolve_permission(&self, mut request: PermissionResolveRequest) -> Result<(), Error> {
        self.scope(&mut request.session_id)?;
        if request.responded_by.as_str().is_empty() {
            request.responded_by = self.client.participant.clone();
        }
        let resolved: PermissionResolveResponse = self.resolve(
            EnvelopeType::ACTION_PERMISSION_RESOLVE_REQUEST,
            &request,
            &request.run_id,
            EnvelopeType::ACTION_PERMISSION_RESOLVE_RESPONSE,
        )?;
        self.answered(&resolved.interaction_id, &request.interaction_id)
    }

    pub fn resolve_input(&self, mut request: UserInputResolveRequest) -> Result<(), Error> {
        self.scope(&mut request.session_id)?;
        if request.responded_by.as_str().is_empty() {
            request.responded_by = self.client.participant.clone();
        }
        let resolved: UserInputResolveResponse = self.resolve(
            EnvelopeType::USER_INPUT_RESOLVE_REQUEST,
            &request,
            &request.run_id,
            EnvelopeType::USER_INPUT_RESOLVE_RESPONSE,
        )?;
        self.answered(&resolved.interaction_id, &request.interaction_id)
    }

    pub fn state(&self) -> Result<SessionState, Error> {
        let path = self.path("/state");
        let response = self.client.exchange(
            Method::GET,
            &path,
            None,
            EnvelopeType::SESSION_STATE_RESPONSE,
        )?;
        let state: SessionState = decode(&response)?;
        self.bind(&path, &response, state.session_id.as_str(), "")?;
        Ok(state)
    }

    pub fn close(&self) -> Result<(), Error> {
        let what = format!("close session {}", self.id);
        let (status, body) = self.client.send(
            Method::POST,
            &self.path("/close"),
            &what,
            Some("application/json"),
            None,
        )?;
        if status == 204 {
            return Ok(());
        }
        self.client.failure_error(status, &body)?;
        Err(Error::Server(Box::new(ServerError {
            status,
            message: format!("close returned status {status}, want 204 No Content"),
            ..ServerError::default()
        })))
    }

    fn catalog(
        &self,
        path: &str,
        allow_degraded: &[&str],
        want: EnvelopeType,
    ) -> Result<(Envelope, String), Error> {
        let query: Vec<String> = allow_degraded
            .iter()
            .map(|key| format!("allow_degraded={}", query_escape(key)))
            .collect();
        let target = if query.is_empty() {
            path.to_owned()
        } else {
            format!("{path}?{}", query.join("&"))
        };
        let response = self.client.exchange(Method::GET, &target, None, want)?;
        let scoped = response.session_id.as_ref().map_or("", |id| id.as_str());
        if scoped != self.id.as_str() {
            return Err(Error::Protocol(format!(
                "client: {path} response is scoped to session {scoped:?}, want {:?}",
                self.id.as_str()
            )));
        }
        match response
            .capability_revision
            .clone()
            .filter(|revision| !revision.is_empty())
        {
            Some(revision) => Ok((response, revision)),
            None => Err(Error::Protocol(format!(
                "client: {path} response carries no capability revision"
            ))),
        }
    }

    fn resolve<T: serde::de::DeserializeOwned + Resolution>(
        &self,
        envelope_type: EnvelopeType,
        payload: &impl Serialize,
        run_id: &RunId,
        want: EnvelopeType,
    ) -> Result<T, Error> {
        let mut envelope = self.client.envelope(envelope_type, payload)?;
        envelope.session_id = Some(self.id.clone());
        envelope.run_id = Some(run_id.clone());
        let path = self.path("/resolve");
        let response = self
            .client
            .exchange(Method::POST, &path, Some(&envelope), want)?;
        let resolved: T = decode(&response)?;
        let (session, run) = resolved.scope();
        self.bind(&path, &response, session.as_str(), run.as_str())?;
        Ok(resolved)
    }

    fn answered(&self, answered: &InteractionId, asked: &InteractionId) -> Result<(), Error> {
        if answered == asked {
            return Ok(());
        }
        Err(Error::Protocol(format!(
            "client: {} response resolves interaction {:?}, want {:?}",
            self.path("/resolve"),
            answered.as_str(),
            asked.as_str()
        )))
    }

    fn bind(
        &self,
        path: &str,
        response: &Envelope,
        payload_session: &str,
        payload_run: &str,
    ) -> Result<(), Error> {
        let scoped = response.session_id.as_ref().map_or("", |id| id.as_str());
        if scoped != self.id.as_str() {
            return Err(Error::Protocol(format!(
                "client: {path} response is scoped to session {scoped:?}, want {:?}",
                self.id.as_str()
            )));
        }
        if payload_session != scoped {
            return Err(Error::Protocol(format!(
                "client: {path} payload names session {payload_session:?}, envelope {scoped:?}"
            )));
        }
        let run = response.run_id.as_ref().map_or("", |id| id.as_str());
        if !payload_run.is_empty() && payload_run != run {
            return Err(Error::Protocol(format!(
                "client: {path} payload names run {payload_run:?}, envelope {run:?}"
            )));
        }
        Ok(())
    }

    fn scope(&self, session_id: &mut SessionId) -> Result<(), Error> {
        if session_id.as_str().is_empty() {
            *session_id = self.id.clone();
        } else if *session_id != self.id {
            return Err(Error::Protocol(format!(
                "client: request session_id {:?} does not match session {:?}",
                session_id.as_str(),
                self.id.as_str()
            )));
        }
        Ok(())
    }

    pub(crate) fn path(&self, suffix: &str) -> String {
        format!("/sessions/{}{suffix}", path_escape(self.id.as_str()))
    }
}

trait Resolution {
    fn scope(&self) -> (&SessionId, &RunId);
}

impl Resolution for PermissionResolveResponse {
    fn scope(&self) -> (&SessionId, &RunId) {
        (&self.session_id, &self.run_id)
    }
}

impl Resolution for UserInputResolveResponse {
    fn scope(&self) -> (&SessionId, &RunId) {
        (&self.session_id, &self.run_id)
    }
}

#[derive(Clone)]
pub struct AgentServiceClient {
    base: String,
    http: Client,
    id_prefix: String,
    ids: Arc<AtomicU64>,
    validator: Option<Arc<Validator>>,
    participant: ParticipantId,
    pub(crate) strict_resume: bool,
}

impl AgentServiceClient {
    pub fn new(addr: &str) -> Result<Self, Error> {
        let http = Client::builder()
            .timeout(None)
            .connect_timeout(Duration::from_secs(30))
            .no_proxy()
            .build()
            .map_err(|err| Error::Transport(format!("client: build HTTP client: {err}")))?;
        let base = if addr.contains("://") {
            addr.to_owned()
        } else {
            format!("http://{addr}")
        };
        Ok(Self {
            base,
            http,
            id_prefix: unique_prefix(),
            ids: Arc::default(),
            validator: None,
            participant: ParticipantId::new(DEFAULT_PARTICIPANT),
            strict_resume: false,
        })
    }

    pub fn with_participant(mut self, participant: ParticipantId) -> Self {
        self.participant = participant;
        self
    }

    pub fn with_http_client(mut self, http: Client) -> Self {
        self.http = http;
        self
    }

    pub fn with_strict_resume(mut self) -> Self {
        self.strict_resume = true;
        self
    }

    pub fn with_envelope_validation(mut self) -> Result<Self, Error> {
        let validator = Validator::tolerant()
            .map_err(|err| Error::Protocol(format!("client: compile OXAP schema: {err}")))?;
        self.validator = Some(Arc::new(validator));
        Ok(self)
    }

    pub fn adapters(&self) -> Result<Vec<AdapterInfo>, Error> {
        #[derive(Deserialize)]
        struct Listing {
            #[serde(default)]
            adapters: Vec<AdapterInfo>,
        }
        let (status, body) = self.get("/adapters", "list adapters", None)?;
        self.failure_error(status, &body)?;
        let listing: Listing = serde_json::from_slice(&body)
            .map_err(|err| Error::Protocol(format!("client: decode adapter listing: {err}")))?;
        Ok(listing.adapters)
    }

    pub fn capabilities(&self, adapter: &str) -> Result<Capabilities, Error> {
        let path = format!("/adapters/{}/capabilities", path_escape(adapter));
        let envelope = self.exchange(
            Method::GET,
            &path,
            None,
            EnvelopeType::CAPABILITIES_RESPONSE,
        )?;
        let descriptor = envelope
            .decode_payload()
            .map_err(|err| Error::Protocol(format!("client: {err}")))?;
        Ok(Capabilities {
            revision: envelope.capability_revision.unwrap_or_default(),
            descriptor,
        })
    }

    pub fn open(&self, adapter: &str, payload: SessionOpenRequest) -> Result<Session, Error> {
        let mut request = self.envelope(EnvelopeType::SESSION_OPEN_REQUEST, &payload)?;
        request.session_id = payload.session_id;
        if !payload.tool_sources.is_empty() {
            request.capability_revision = Some(self.capabilities(adapter)?.revision);
        }
        let path = format!("/adapters/{}/sessions", path_escape(adapter));
        let envelope = self.exchange(
            Method::POST,
            &path,
            Some(&request),
            EnvelopeType::SESSION_OPEN_RESPONSE,
        )?;
        let opened: SessionOpenResponse = envelope
            .decode_payload()
            .map_err(|err| Error::Protocol(format!("client: {err}")))?;
        let scoped = envelope.session_id.unwrap_or_default();
        if opened.session_id != scoped {
            return Err(Error::Protocol(format!(
                "client: open response payload names session {:?}, envelope {:?}",
                opened.session_id.as_str(),
                scoped.as_str()
            )));
        }
        if opened.session_id.as_str().is_empty() {
            return Err(Error::Protocol(
                "client: open response carries no session id".into(),
            ));
        }
        Ok(Session {
            client: self.clone(),
            id: opened.session_id,
            adapter: adapter.to_owned(),
            steers: Arc::default(),
        })
    }

    fn envelope(
        &self,
        envelope_type: EnvelopeType,
        payload: &impl Serialize,
    ) -> Result<Envelope, Error> {
        let id = format!(
            "client-{}-{}",
            self.id_prefix,
            self.ids.fetch_add(1, Ordering::Relaxed) + 1
        );
        Envelope::new(envelope_type.clone(), id, payload)
            .map_err(|err| Error::Protocol(format!("client: build {envelope_type}: {err}")))
    }

    fn get(&self, path: &str, what: &str, accept: Option<&str>) -> Result<(u16, Vec<u8>), Error> {
        self.send(Method::GET, path, what, accept, None)
    }

    fn send(
        &self,
        method: Method,
        path: &str,
        what: &str,
        accept: Option<&str>,
        body: Option<Vec<u8>>,
    ) -> Result<(u16, Vec<u8>), Error> {
        let mut request = self.request(method, path);
        if let Some(accept) = accept {
            request = request.header("Accept", accept);
        }
        if let Some(body) = body {
            request = request
                .header("Content-Type", "application/json")
                .body(body);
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

    fn exchange(
        &self,
        method: Method,
        path: &str,
        request: Option<&Envelope>,
        want: EnvelopeType,
    ) -> Result<Envelope, Error> {
        let what = format!("{method} {path}");
        let body = request
            .map(|request| {
                serde_json::to_vec(request).map_err(|err| {
                    Error::Protocol(format!("client: encode {}: {err}", request.envelope_type))
                })
            })
            .transpose()?;
        let (status, raw) = self.send(method, path, &what, Some("application/json"), body)?;
        if status == 204 {
            return Err(Error::Protocol(format!(
                "client: {path} returned no content where {want} was expected"
            )));
        }
        if let Err(err) = self.failure_error(status, &raw) {
            if let (Error::Server(server), Some(request)) = (&err, request) {
                if let Some(failure) = &server.envelope {
                    correlation_defect(path, "error response", failure, request)?;
                }
            }
            return Err(err);
        }
        let envelope = Envelope::parse(&raw).map_err(|err| {
            Error::Protocol(format!("client: decode {path} response envelope: {err}"))
        })?;
        self.check_envelope(&envelope.envelope_type, &raw)?;
        if envelope.envelope_type != want {
            return Err(Error::Protocol(format!(
                "client: {path} returned {}, want {want}",
                envelope.envelope_type
            )));
        }
        if let Some(request) = request {
            correlation_defect(path, "response", &envelope, request)?;
        }
        Ok(envelope)
    }

    pub(crate) fn failure_error(&self, status: u16, body: &[u8]) -> Result<(), Error> {
        let err = match status_error(status, body) {
            Ok(()) => return Ok(()),
            Err(err) => err,
        };
        if let Error::Server(server) = &err {
            if let Some(envelope) = &server.envelope {
                self.check_envelope(&envelope.envelope_type, body)?;
            }
        }
        Err(err)
    }

    pub(crate) fn check_envelope(
        &self,
        envelope_type: &EnvelopeType,
        raw: &[u8],
    ) -> Result<(), Error> {
        let Some(validator) = &self.validator else {
            return Ok(());
        };
        let value: Value = serde_json::from_slice(raw).map_err(|err| {
            Error::Protocol(format!(
                "client: decode {envelope_type} for validation: {err}"
            ))
        })?;
        match validator.schema_diagnostic(&value, "inbound") {
            None => Ok(()),
            Some(diagnostic) => Err(Error::Protocol(format!(
                "client: inbound {envelope_type} failed schema validation: {} at {:?}: {}",
                diagnostic.code, diagnostic.pointer, diagnostic.message
            ))),
        }
    }

    pub(crate) fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.http.request(method, self.url(path))
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base.trim_end_matches('/'))
    }
}

pub fn final_text(envelope: &Envelope) -> Option<String> {
    if envelope.envelope_type != EnvelopeType::RUN_COMPLETED {
        return None;
    }
    let payload: RunCompletedPayload = envelope.decode_payload().ok()?;
    payload.final_response.content.text()
}

fn decode<T: serde::de::DeserializeOwned>(envelope: &Envelope) -> Result<T, Error> {
    envelope
        .decode_payload()
        .map_err(|err| Error::Protocol(format!("client: {err}")))
}

fn correlation_defect(
    path: &str,
    what: &str,
    reply: &Envelope,
    request: &Envelope,
) -> Result<(), Error> {
    let cited = reply.in_reply_to.as_ref().map_or("", |id| id.as_str());
    if cited != request.id.as_str() {
        return Err(Error::Protocol(format!(
            "client: {path} {what} cites correlation {cited:?}, want the request id {:?}",
            request.id.as_str()
        )));
    }
    let scopes = [
        (
            "session",
            request.session_id.as_ref().map_or("", |id| id.as_str()),
            reply.session_id.as_ref().map_or("", |id| id.as_str()),
        ),
        (
            "run",
            request.run_id.as_ref().map_or("", |id| id.as_str()),
            reply.run_id.as_ref().map_or("", |id| id.as_str()),
        ),
    ];
    for (scope, want, got) in scopes {
        if !want.is_empty() && got != want {
            return Err(Error::Protocol(format!(
                "client: {path} {what} is scoped to {scope} {got:?}, want {want:?}"
            )));
        }
    }
    Ok(())
}

fn unique_prefix() -> String {
    let mut buffer = [0u8; 4];
    match getrandom::fill(&mut buffer) {
        Ok(()) => buffer.iter().map(|byte| format!("{byte:02x}")).collect(),
        Err(_) => format!(
            "{:x}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ),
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

pub(crate) fn query_escape(value: &str) -> String {
    let mut escaped = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            escaped.push(byte as char);
        } else if byte == b' ' {
            escaped.push('+');
        } else {
            escaped.push_str(&format!("%{byte:02X}"));
        }
    }
    escaped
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
