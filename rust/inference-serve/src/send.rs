use std::cell::RefCell;
use std::io::Read;
use std::rc::Rc;
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use oxap_provider::{
    bearer_value, build_anthropic_body, build_anthropic_headers, build_openai_body,
    stream_anthropic, stream_openai, Event, Model,
};
use reqwest::blocking::{Client, Response};
use serde_json::{Map, Value};

use crate::envelope::{Envelope, CODE_PROVIDER_UNAVAILABLE};
use crate::pump::{CODE_ABORTED, CODE_ENDPOINT_ERROR, REASON_CANCELLED};
use crate::runner::{Launch, Runner};
use crate::state::State;
use crate::usage::failure_code;

const MAX_ERROR_BODY: usize = 64 * 1024;
const ANTHROPIC_WIRE: &str = "anthropic-messages";
const CANCEL_POLL: Duration = Duration::from_millis(20);

fn held(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Runner {
    pub fn stream(
        &self,
        launch: Launch,
        cancelled: &dyn Fn() -> bool,
        emit: &mut dyn FnMut(Envelope),
    ) {
        let Launch {
            state,
            model,
            conversation,
            options,
            anthropic,
            key,
            headers: extra,
        } = launch;
        let mut fail = |state: &Mutex<State>, code: &str, message: &str| {
            if let Ok(envelope) = held(state).failed(code, message) {
                emit(envelope);
            }
        };
        let anthropic_wire = model.api == ANTHROPIC_WIRE;
        let (body, wire_headers) = if anthropic_wire {
            let (body, _) = build_anthropic_body(&model, &conversation, &anthropic, &key);
            (body, build_anthropic_headers(&key, &[]))
        } else {
            let body = build_openai_body(&model, &conversation, &options);
            (body, vec![("authorization".into(), bearer_value(&key))])
        };
        let mut headers: Vec<(String, String)> = vec![
            ("content-type".into(), "application/json".into()),
            ("accept".into(), "text/event-stream".into()),
        ];
        for (name, value) in wire_headers {
            set(&mut headers, name, value, true);
        }
        for (name, value) in extra {
            set(&mut headers, name, value, false);
        }
        let base_url = model.base_url.as_deref().unwrap_or_default();
        let Some(url) = self
            .catalog
            .request_url_for_wire(&model.provider, &model.api, base_url)
        else {
            fail(
                &state,
                CODE_ENDPOINT_ERROR,
                "the endpoint has no request url for this wire",
            );
            return;
        };
        let aborted = "the caller cancelled this inference";
        if cancelled() {
            fail(&state, CODE_ABORTED, aborted);
            return;
        }
        let response = match self.send(&url, body.to_string(), &headers) {
            Ok(response) => response,
            Err(_) if cancelled() => {
                fail(&state, CODE_ABORTED, aborted);
                return;
            }
            Err(error) => {
                let message = format!("{} request failed: {error}", model.provider);
                fail(&state, failure_code(&message), &message);
                return;
            }
        };
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            let mut detail = Vec::new();
            let _ = response
                .take(MAX_ERROR_BODY as u64)
                .read_to_end(&mut detail);
            let message = http_failure(&model, status, &detail);
            fail(&state, failure_code(&message), &message);
            return;
        }
        let now = self.clock();
        let pump_now = now.clone();
        let mut sink = |event: Event| {
            let event = match event {
                Event::Error { .. } if cancelled() => Event::Error {
                    reason: REASON_CANCELLED.into(),
                },
                event => event,
            };
            let pumped = held(&state).pump(&event, pump_now());
            if let Ok(out) = pumped {
                out.into_iter().for_each(&mut *emit);
            }
        };
        let clock = move || now();
        let response = Interruptible::new(response, cancelled);
        if anthropic_wire {
            let seen = Rc::new(RefCell::new(Vec::new()));
            let body = Recorded {
                response,
                seen: seen.clone(),
            };
            let raw = move || String::from_utf8_lossy(&seen.borrow()).into_owned();
            stream_anthropic(model, &options, clock, body, cancelled, raw, &mut sink);
        } else {
            stream_openai(model, &options, clock, response, cancelled, &mut sink);
        }
        let mut state = held(&state);
        if !state.terminal {
            if let Ok(envelope) = state.failed(
                CODE_PROVIDER_UNAVAILABLE,
                "the provider stream ended with no result",
            ) {
                emit(envelope);
            }
        }
    }

    fn send(
        &self,
        url: &str,
        body: String,
        headers: &[(String, String)],
    ) -> reqwest::Result<Response> {
        let client = match &self.client {
            Some(client) => client.clone(),
            None => Client::builder().timeout(None).build()?,
        };
        let mut request = client.post(url).body(body);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        request.send()
    }

    fn clock(&self) -> Arc<dyn Fn() -> i64 + Send + Sync> {
        self.now.clone().unwrap_or_else(|| {
            Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_millis() as i64)
            })
        })
    }
}

fn set(headers: &mut Vec<(String, String)>, name: String, value: String, replace: bool) {
    match headers
        .iter_mut()
        .find(|(held, _)| held.eq_ignore_ascii_case(&name))
    {
        Some(held) if replace => held.1 = value,
        Some(_) => {}
        None => headers.push((name, value)),
    }
}

struct Interruptible<'a> {
    chunks: mpsc::Receiver<std::io::Result<Vec<u8>>>,
    pending: Vec<u8>,
    cancelled: &'a dyn Fn() -> bool,
}

impl<'a> Interruptible<'a> {
    fn new(mut body: Response, cancelled: &'a dyn Fn() -> bool) -> Self {
        let (sender, chunks) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut buffer = vec![0; 16 * 1024];
            loop {
                let read = body.read(&mut buffer);
                let more = matches!(read, Ok(count) if count > 0);
                if sender
                    .send(read.map(|count| buffer[..count].to_vec()))
                    .is_err()
                    || !more
                {
                    return;
                }
            }
        });
        Interruptible {
            chunks,
            pending: Vec::new(),
            cancelled,
        }
    }
}

impl Read for Interruptible<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        while self.pending.is_empty() {
            if (self.cancelled)() {
                return Err(std::io::Error::other(REASON_CANCELLED));
            }
            match self.chunks.recv_timeout(CANCEL_POLL) {
                Ok(Ok(chunk)) if chunk.is_empty() => return Ok(0),
                Ok(Ok(chunk)) => self.pending = chunk,
                Ok(Err(error)) => return Err(error),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(0),
            }
        }
        let count = buffer.len().min(self.pending.len());
        buffer[..count].copy_from_slice(&self.pending[..count]);
        self.pending.drain(..count);
        Ok(count)
    }
}

struct Recorded<R> {
    response: R,
    seen: Rc<RefCell<Vec<u8>>>,
}

impl<R: Read> Read for Recorded<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.response.read(buffer)?;
        let mut seen = self.seen.borrow_mut();
        let keep = read.min(MAX_ERROR_BODY.saturating_sub(seen.len()));
        seen.extend_from_slice(&buffer[..keep]);
        Ok(read)
    }
}

fn http_failure(model: &Model, status: u16, body: &[u8]) -> String {
    if model.api == ANTHROPIC_WIRE {
        let hint = if status == 401 {
            " (check ANTHROPIC_API_KEY is valid)"
        } else {
            ""
        };
        return format!(
            "anthropic request failed: HTTP {status}{hint}{}",
            anthropic_error_detail(body)
        );
    }
    format!(
        "{} request failed: HTTP {status}{}",
        model.provider,
        error_detail(body)
    )
}

fn text<'a>(object: &'a Map<String, Value>, key: &str) -> &'a str {
    object.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn wrapped(kind: &str, message: &str) -> String {
    match (kind.is_empty(), message.is_empty()) {
        (false, false) => format!(" ({kind}: {message})"),
        (true, false) => format!(" ({message})"),
        (false, true) => format!(" ({kind})"),
        (true, true) => String::new(),
    }
}

fn error_detail(body: &[u8]) -> String {
    let Ok(Value::Object(root)) = serde_json::from_slice(body) else {
        return String::new();
    };
    match root.get("error") {
        Some(Value::Object(error)) => wrapped(text(error, "type"), text(error, "message")),
        Some(error) => wrapped("", error.as_str().unwrap_or_default()),
        None => match text(&root, "detail") {
            "" => wrapped("", text(&root, "message")),
            detail => wrapped("", detail),
        },
    }
}

fn anthropic_error_detail(body: &[u8]) -> String {
    let Ok(Value::Object(root)) = serde_json::from_slice(body) else {
        return String::new();
    };
    let Some(Value::Object(error)) = root.get("error") else {
        return String::new();
    };
    match text(error, "message") {
        "" => String::new(),
        message => wrapped(text(error, "type"), message),
    }
}
