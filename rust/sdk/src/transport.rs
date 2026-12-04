use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;

use crate::error::{Error, Result};
use crate::wire::{
    Frame, AGENT_PROFILE, OXAP_PROTOCOL, OXAP_VERSION, PROVIDER_PROFILE, SDK_PARTICIPANT,
};

const SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum RouteKey {
    Stream(String),
    Inference(String),
    Session(String),
    Reply(String),
}

#[derive(Default)]
struct RouterState {
    streams: HashMap<String, mpsc::UnboundedSender<Frame>>,
    orphaned_flows: HashMap<String, Vec<Frame>>,
    inferences: HashMap<String, mpsc::UnboundedSender<Frame>>,
    orphaned_inferences: HashMap<String, Vec<Frame>>,
    sessions: HashMap<String, mpsc::UnboundedSender<Frame>>,
    replies: HashMap<String, mpsc::UnboundedSender<Frame>>,
    closed: Option<String>,
}

pub(crate) struct Router {
    state: Mutex<RouterState>,
    closed_tx: watch::Sender<bool>,
    closed_rx: watch::Receiver<bool>,
}

impl Router {
    fn new() -> Self {
        let (closed_tx, closed_rx) = watch::channel(false);
        Self {
            state: Mutex::new(RouterState::default()),
            closed_tx,
            closed_rx,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RouterState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn dispatch(&self, frame: Frame) {
        let mut state = self.lock();

        if let Some(reply_to) = frame.in_reply_to.as_deref() {
            if let Some(sender) = state.replies.get(reply_to) {
                let _ = sender.send(frame);
                return;
            }
        }

        if frame.profile.as_deref() == Some(AGENT_PROFILE) {
            if let Some(flow_id) = frame.payload_str("flow_id").map(str::to_owned) {
                if let Some(sender) = state.streams.get(&flow_id) {
                    let _ = sender.send(frame);
                    return;
                }
                if state.orphaned_flows.len() < 64 || state.orphaned_flows.contains_key(&flow_id) {
                    let buffered = state.orphaned_flows.entry(flow_id).or_default();
                    if buffered.len() < 256 {
                        buffered.push(frame);
                    }
                }
                return;
            }
        }

        if let Some(inference_id) = frame.inference_id.as_deref() {
            if let Some(sender) = state.inferences.get(inference_id) {
                let _ = sender.send(frame);
                return;
            }
            if state.orphaned_inferences.len() < 64
                || state.orphaned_inferences.contains_key(inference_id)
            {
                let buffered = state
                    .orphaned_inferences
                    .entry(inference_id.to_owned())
                    .or_default();
                if buffered.len() < 256 {
                    buffered.push(frame);
                }
            }
            return;
        }

        if let Some(session_id) = frame.session_id.as_deref() {
            if let Some(sender) = state.sessions.get(session_id) {
                let _ = sender.send(frame);
                return;
            }
        }

        tracing::debug!(
            frame_type = %frame.kind,
            session_id = ?frame.session_id,
            in_reply_to = ?frame.in_reply_to,
            "dropping frame with no registered route"
        );
    }

    fn close(&self, reason: String) {
        let mut state = self.lock();
        if state.closed.is_none() {
            state.closed = Some(reason);
        }
        state.streams.clear();
        state.orphaned_flows.clear();
        state.inferences.clear();
        state.orphaned_inferences.clear();
        state.sessions.clear();
        state.replies.clear();
        drop(state);
        let _ = self.closed_tx.send(true);
    }

    fn closed_reason(&self) -> Option<String> {
        self.lock().closed.clone()
    }

    fn unregister(&self, keys: &[RouteKey]) {
        let mut state = self.lock();
        for key in keys {
            match key {
                RouteKey::Stream(id) => {
                    state.streams.remove(id);
                }
                RouteKey::Inference(id) => {
                    state.inferences.remove(id);
                }
                RouteKey::Session(id) => {
                    state.sessions.remove(id);
                }
                RouteKey::Reply(id) => {
                    state.replies.remove(id);
                }
            }
        }
    }
}

pub(crate) struct Subscription {
    router: Arc<Router>,
    receiver: mpsc::UnboundedReceiver<Frame>,
    keys: Vec<RouteKey>,
    closed: watch::Receiver<bool>,
    owns_session: bool,
}

impl Subscription {
    pub(crate) fn owns_session(&self) -> bool {
        self.owns_session
    }

    pub(crate) async fn next(&mut self) -> Result<Frame> {
        loop {
            if let Ok(frame) = self.receiver.try_recv() {
                return Ok(frame);
            }
            if *self.closed.borrow() {
                if let Ok(frame) = self.receiver.try_recv() {
                    return Ok(frame);
                }
                return Err(self.closed_error());
            }
            tokio::select! {
                frame = self.receiver.recv() => {
                    return match frame {
                        Some(frame) => Ok(frame),
                        None => Err(self.closed_error()),
                    };
                }
                changed = self.closed.changed() => {
                    if changed.is_err() {
                        return Err(self.closed_error());
                    }
                }
            }
        }
    }

    fn closed_error(&self) -> Error {
        Error::transport_stream(
            self.router
                .closed_reason()
                .unwrap_or_else(|| "transport closed".to_owned()),
        )
    }

    pub(crate) async fn next_within(
        &mut self,
        timeout: Duration,
        operation: &str,
    ) -> Result<Frame> {
        match tokio::time::timeout(timeout, self.next()).await {
            Ok(frame) => frame,
            Err(_) => Err(Error::transport_stream(format!(
                "timed out waiting for {operation} after {}ms",
                timeout.as_millis()
            ))),
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.router.unregister(&self.keys);
    }
}

struct Inner {
    router: Arc<Router>,
    outbound: Mutex<Option<mpsc::UnboundedSender<String>>>,
    shutdown: Mutex<Option<oneshot::Sender<()>>>,
    supervisor: Mutex<Option<JoinHandle<()>>>,
    reader: Mutex<Option<JoinHandle<()>>>,
    writer: Mutex<Option<JoinHandle<()>>>,
    closing: AtomicBool,
    agent_revision: Mutex<Option<String>>,
    agent_endpoint: Mutex<String>,
    agent_features: Mutex<Vec<String>>,
    agent_source: Mutex<String>,
    agent_only: AtomicBool,
}

impl Drop for Inner {
    fn drop(&mut self) {
        take(&self.outbound);
        if let Some(signal) = take(&self.shutdown) {
            let _ = signal.send(());
        }
        if let Some(handle) = take(&self.reader) {
            handle.abort();
        }
        if let Some(handle) = take(&self.writer) {
            handle.abort();
        }
    }
}

fn take<T>(slot: &Mutex<Option<T>>) -> Option<T> {
    slot.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
}

#[derive(Debug, Clone)]
pub(crate) struct TransportOptions {
    pub command: std::path::PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<std::path::PathBuf>,
    pub env: Vec<(String, String)>,
    pub env_clear: bool,
    pub expected_protocol_version: String,
    pub handshake_timeout: Duration,
}

pub(crate) struct Transport {
    inner: Arc<Inner>,
}

impl Transport {
    pub(crate) async fn connect(options: TransportOptions) -> Result<Self> {
        let mut command = Command::new(&options.command);
        command
            .args(&options.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true);
        if let Some(cwd) = &options.cwd {
            command.current_dir(cwd);
        }
        if options.env_clear {
            command.env_clear();
        }
        for (key, value) in &options.env {
            command.env(key, value);
        }

        let mut child: Child = command.spawn().map_err(|err| {
            Error::transport(format!(
                "failed to spawn {}: {err}",
                options.command.display()
            ))
        })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::transport("child stdin was not piped"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::transport("child stdout was not piped"))?;

        let router = Arc::new(Router::new());

        let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<String>();
        let writer = tokio::spawn(async move {
            let mut stdin = stdin;
            while let Some(line) = outbound_rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                if stdin.write_all(b"\n").await.is_err() {
                    break;
                }
                if stdin.flush().await.is_err() {
                    break;
                }
            }
        });

        let reader_router = Arc::clone(&router);
        let reader = tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            loop {
                match lines.next_line().await {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        match Frame::parse(trimmed) {
                            Ok(frame) => {
                                let protocol = frame.raw.get("protocol").and_then(Value::as_str);
                                let version = frame.raw.get("version").and_then(Value::as_str);
                                if protocol != Some(OXAP_PROTOCOL) || version != Some(OXAP_VERSION)
                                {
                                    reader_router.close(format!(
                                        "OXAP frame is on {} {}, not {OXAP_PROTOCOL} {OXAP_VERSION}",
                                        protocol.unwrap_or("no protocol"),
                                        version.unwrap_or("no version")
                                    ));
                                    return;
                                }
                                reader_router.dispatch(frame);
                            }
                            Err(err) => {
                                tracing::warn!(error = %err, "discarding unparseable frame");
                            }
                        }
                    }
                    Ok(None) => {
                        reader_router.close("stdio stream ended".to_owned());
                        return;
                    }
                    Err(err) => {
                        reader_router.close(format!("stdio read failed: {err}"));
                        return;
                    }
                }
            }
        });

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let supervisor_router = Arc::clone(&router);
        let supervisor = tokio::spawn(async move {
            supervise(child, shutdown_rx, supervisor_router).await;
        });

        let inner = Arc::new(Inner {
            router: Arc::clone(&router),
            outbound: Mutex::new(Some(outbound_tx)),
            shutdown: Mutex::new(Some(shutdown_tx)),
            supervisor: Mutex::new(Some(supervisor)),
            reader: Mutex::new(Some(reader)),
            writer: Mutex::new(Some(writer)),
            closing: AtomicBool::new(false),
            agent_revision: Mutex::new(None),
            agent_endpoint: Mutex::new(String::new()),
            agent_features: Mutex::new(Vec::new()),
            agent_source: Mutex::new(String::new()),
            agent_only: AtomicBool::new(false),
        });
        let transport = Self { inner };

        transport
            .initialize_oxap(&options)
            .await
            .inspect_err(|_| transport.begin_shutdown())?;
        Ok(transport)
    }

    pub(crate) fn agent_endpoint(&self) -> String {
        self.inner
            .agent_endpoint
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn agent_source(&self) -> String {
        self.inner
            .agent_source
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn advertises(&self, feature: &str) -> bool {
        self.inner
            .agent_features
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .any(|advertised| advertised == feature)
    }

    async fn initialize_oxap(&self, options: &TransportOptions) -> Result<()> {
        let response = self
            .request_oxap(
                AGENT_PROFILE,
                "protocol.initialize.request",
                json!({
                    "protocol_versions": [options.expected_protocol_version],
                    "profiles": [AGENT_PROFILE], "participant": { "id": SDK_PARTICIPANT }
                }),
                None,
                options.handshake_timeout,
            )
            .await?;
        if response.kind != "protocol.initialize.response"
            || response.payload_str("protocol_version")
                != Some(options.expected_protocol_version.as_str())
            || response.payload_str("profile") != Some(AGENT_PROFILE)
        {
            return Err(Error::protocol(
                "OXAP agent initialization failed",
                Some("protocol_mismatch"),
            ));
        }
        let capabilities = self
            .request_oxap(
                AGENT_PROFILE,
                "capabilities.request",
                json!({}),
                None,
                options.handshake_timeout,
            )
            .await?;
        let revision = capabilities
            .raw
            .get("capability_revision")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                Error::protocol(
                    "OXAP capabilities omitted capability_revision",
                    Some("malformed_response"),
                )
            })?;
        if capabilities.kind != "capabilities.response" {
            return Err(Error::protocol(
                "OXAP agent capabilities failed",
                Some("protocol_mismatch"),
            ));
        }
        *self
            .inner
            .agent_revision
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(revision.to_owned());
        let described = capabilities.payload();
        *self
            .inner
            .agent_endpoint
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = described
            .get("endpoint")
            .and_then(|endpoint| endpoint.get("id"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        *self
            .inner
            .agent_features
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = described
            .get("features")
            .and_then(Value::as_object)
            .map(|features| {
                features
                    .iter()
                    .filter(|(_, support)| {
                        support.get("level").and_then(Value::as_str) != Some("unavailable")
                    })
                    .map(|(name, _)| name.clone())
                    .collect()
            })
            .unwrap_or_default();
        *self
            .inner
            .agent_source
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            declared_tool_source(described.get("sources"));
        let describe = match self
            .request_oxap(
                PROVIDER_PROFILE,
                "provider.describe.request",
                json!({}),
                None,
                options.handshake_timeout,
            )
            .await
        {
            Ok(describe) => describe,
            Err(Error::Protocol {
                code: Some(code), ..
            }) if matches!(
                code.as_str(),
                "invalid_request" | "unsupported_request" | "unsupported_feature"
            ) =>
            {
                self.inner.agent_only.store(true, Ordering::Release);
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        if describe.kind != "provider.describe.response" {
            return Err(Error::protocol(
                "OXAP provider description failed",
                Some("protocol_mismatch"),
            ));
        }
        Ok(())
    }

    pub(crate) async fn request_oxap(
        &self,
        profile: &str,
        kind: &str,
        payload: Value,
        scope: Option<(&str, &str)>,
        timeout: Duration,
    ) -> Result<Frame> {
        if profile == PROVIDER_PROFILE && self.inner.agent_only.load(Ordering::Acquire) {
            return Err(crate::oxap::unsupported("the model-provider-core profile"));
        }
        let id = crate::ids::new_ulid();
        let mut subscription = self.subscribe_reply(&id);
        self.send_oxap(profile, kind, &id, payload, scope)?;
        let response = subscription.next_within(timeout, kind).await?;
        let refusal = response.kind == "error.response" || response.kind == "protocol.error";
        if !refusal && response.profile.as_deref() != Some(profile) {
            return Err(Error::protocol(
                "response is not on the requested OXAP profile and version",
                Some("protocol_mismatch"),
            ));
        }
        if refusal {
            let err = response
                .payload()
                .get("error")
                .unwrap_or(response.payload());
            return Err(Error::protocol(
                err.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("OXAP request failed"),
                err.get("code").and_then(Value::as_str),
            ));
        }
        Ok(response)
    }

    pub(crate) fn send_oxap(
        &self,
        profile: &str,
        kind: &str,
        id: &str,
        payload: Value,
        scope: Option<(&str, &str)>,
    ) -> Result<()> {
        self.send_oxap_scoped(profile, kind, id, payload, scope.as_slice())
    }

    pub(crate) fn send_oxap_scoped(
        &self,
        profile: &str,
        kind: &str,
        id: &str,
        payload: Value,
        scopes: &[(&str, &str)],
    ) -> Result<()> {
        let mut envelope = json!({ "protocol": OXAP_PROTOCOL, "version": OXAP_VERSION, "profile": profile, "type": kind, "id": id, "payload": payload });
        if profile == AGENT_PROFILE
            && kind != "protocol.initialize.request"
            && kind != "capabilities.request"
        {
            if let Some(revision) = self
                .inner
                .agent_revision
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
            {
                if let Some(fields) = envelope.as_object_mut() {
                    fields.insert("capability_revision".to_owned(), json!(revision));
                }
            }
        }
        for (key, value) in scopes {
            if let Some(fields) = envelope.as_object_mut() {
                fields.insert((*key).to_owned(), Value::String((*value).to_owned()));
            }
        }
        self.send_line(envelope.to_string())
    }

    fn subscribe_reply(&self, id: &str) -> Subscription {
        let (sender, receiver) = mpsc::unbounded_channel();
        self.inner
            .router
            .lock()
            .replies
            .insert(id.to_owned(), sender);
        Subscription {
            router: Arc::clone(&self.inner.router),
            receiver,
            keys: vec![RouteKey::Reply(id.to_owned())],
            closed: self.inner.router.closed_rx.clone(),
            owns_session: true,
        }
    }

    pub(crate) fn subscribe_inference(&self, id: &str) -> Subscription {
        let (sender, receiver) = mpsc::unbounded_channel();
        {
            let mut state = self.inner.router.lock();
            state.inferences.insert(id.to_owned(), sender.clone());
            for frame in state.orphaned_inferences.remove(id).unwrap_or_default() {
                let _ = sender.send(frame);
            }
        }
        Subscription {
            router: Arc::clone(&self.inner.router),
            receiver,
            keys: vec![RouteKey::Inference(id.to_owned())],
            closed: self.inner.router.closed_rx.clone(),
            owns_session: true,
        }
    }

    pub(crate) fn subscribe_stream(&self, stream_id: &str) -> Subscription {
        let (sender, receiver) = mpsc::unbounded_channel();
        {
            let mut state = self.inner.router.lock();
            state.streams.insert(stream_id.to_owned(), sender.clone());
            for frame in state.orphaned_flows.remove(stream_id).unwrap_or_default() {
                let _ = sender.send(frame);
            }
        }
        Subscription {
            router: Arc::clone(&self.inner.router),
            receiver,
            keys: vec![RouteKey::Stream(stream_id.to_owned())],
            closed: self.inner.router.closed_rx.clone(),
            owns_session: true,
        }
    }

    pub(crate) fn subscribe_session(&self, session_id: &str) -> Subscription {
        let (sender, receiver) = mpsc::unbounded_channel();
        let mut keys = Vec::new();
        let owns_session = {
            let mut state = self.inner.router.lock();
            if state.sessions.contains_key(session_id) {
                false
            } else {
                state.sessions.insert(session_id.to_owned(), sender);
                keys.push(RouteKey::Session(session_id.to_owned()));
                true
            }
        };
        Subscription {
            router: Arc::clone(&self.inner.router),
            receiver,
            keys,
            closed: self.inner.router.closed_rx.clone(),
            owns_session,
        }
    }

    fn send_line(&self, line: String) -> Result<()> {
        tracing::trace!("sending protocol frame");
        let guard = self
            .inner
            .outbound
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match guard.as_ref() {
            Some(sender) => sender.send(line).map_err(|_| {
                Error::transport_stream(
                    self.inner
                        .router
                        .closed_reason()
                        .unwrap_or_else(|| "transport is closed".to_owned()),
                )
            }),
            None => Err(Error::transport_stream("transport is closed")),
        }
    }

    fn begin_shutdown(&self) {
        self.inner.closing.store(true, Ordering::SeqCst);
        take(&self.inner.outbound);
        if let Some(signal) = take(&self.inner.shutdown) {
            let _ = signal.send(());
        }
    }

    pub(crate) async fn close(&self) {
        self.begin_shutdown();
        if let Some(handle) = take(&self.inner.supervisor) {
            let _ = handle.await;
        }
        if let Some(handle) = take(&self.inner.writer) {
            let _ = handle.await;
        }
        if let Some(handle) = take(&self.inner.reader) {
            let _ = handle.await;
        }
        self.inner.router.close("transport closed".to_owned());
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.inner.closing.load(Ordering::SeqCst) || self.inner.router.closed_reason().is_some()
    }
}

async fn supervise(mut child: Child, shutdown: oneshot::Receiver<()>, router: Arc<Router>) {
    tokio::select! {
        status = child.wait() => {
            let reason = match status {
                Ok(status) => format!("stdio process exited ({status})"),
                Err(err) => format!("stdio process could not be reaped: {err}"),
            };
            router.close(reason);
        }
        _ = shutdown => {
            match tokio::time::timeout(SHUTDOWN_GRACE, child.wait()).await {
                Ok(_) => {}
                Err(_) => {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                }
            }
            router.close("transport closed".to_owned());
        }
    }
}

fn declared_tool_source(sources: Option<&Value>) -> String {
    let mut first = String::new();
    for source in sources.and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = source
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        if source.get("kind").and_then(Value::as_str) == Some("native") {
            return id.to_owned();
        }
        if first.is_empty() {
            first = id.to_owned();
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(line: &str) -> Frame {
        Frame::parse(line).expect("frame parses")
    }

    #[tokio::test]
    async fn correlated_replies_beat_the_route() {
        let router = Arc::new(Router::new());
        let (owner_tx, mut owner_rx) = mpsc::unbounded_channel();
        let (route_tx, mut route_rx) = mpsc::unbounded_channel();
        {
            let mut state = router.lock();
            state.replies.insert("REQ".to_owned(), owner_tx);
            state.sessions.insert("SESS".to_owned(), route_tx);
        }

        router.dispatch(frame(
            r#"{"type":"nack","session_id":"SESS","message_id":"M","in_reply_to":"REQ","payload":{}}"#,
        ));
        router.dispatch(frame(
            r#"{"type":"agent_event","session_id":"SESS","message_id":"M2","payload":{}}"#,
        ));

        assert_eq!(owner_rx.recv().await.expect("reply").kind, "nack");
        assert_eq!(route_rx.recv().await.expect("event").kind, "agent_event");
    }

    #[tokio::test]
    async fn a_reply_to_an_unregistered_request_is_not_stolen_by_the_route() {
        let router = Arc::new(Router::new());
        let (route_tx, mut route_rx) = mpsc::unbounded_channel();
        router
            .lock()
            .sessions
            .insert("SESS".to_owned(), route_tx.clone());

        router.dispatch(frame(
            r#"{"type":"run.cancelled","session_id":"SESS","id":"M","in_reply_to":"GONE","payload":{}}"#,
        ));
        assert_eq!(route_rx.recv().await.expect("frame").kind, "run.cancelled");
    }

    #[tokio::test]
    async fn frames_with_no_route_are_dropped() {
        let router = Arc::new(Router::new());
        let (tx, mut rx) = mpsc::unbounded_channel();
        router.lock().sessions.insert("MINE".to_owned(), tx);
        router.dispatch(frame(
            r#"{"type":"agent_event","session_id":"OTHER","message_id":"M","payload":{}}"#,
        ));
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn closing_the_router_wakes_waiters_with_the_reason() {
        let router = Arc::new(Router::new());
        let (tx, rx) = mpsc::unbounded_channel();
        router.lock().streams.insert("S".to_owned(), tx.clone());
        let mut subscription = Subscription {
            router: Arc::clone(&router),
            receiver: rx,
            keys: vec![RouteKey::Stream("S".to_owned())],
            closed: router.closed_rx.clone(),
            owns_session: true,
        };
        router.close("stdio process exited (exit status: 1)".to_owned());
        let err = subscription.next().await.unwrap_err();
        assert!(err.message().contains("exit status: 1"), "{err}");
    }
}
