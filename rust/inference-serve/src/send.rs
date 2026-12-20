use std::cell::RefCell;
use std::future::Future;
use std::io::Read;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use oxap_provider::{
    azure_request_url, bearer_value, build_anthropic_body, build_anthropic_headers,
    build_azure_body, build_azure_headers, build_google_body, build_google_headers,
    build_ollama_body, build_openai_body, build_responses_body, conversation_id, error_detail,
    google_request_url, ollama_request_url, retry_after_millis, stream_anthropic, stream_azure,
    stream_google, stream_ollama, stream_openai, stream_responses, with_output_limit_hint,
    Attempts, ContentPart, Context, Event, Message, Model, ResponsesOptions, UserContent,
    AZURE_OPENAI_RESPONSES_API, GOOGLE_GENERATIVE_API, OPENAI_CODEX_RESPONSES_API,
    OPENAI_RESPONSES_API,
};
use reqwest::{Client, Response};
use serde_json::{Map, Value};
use tokio::runtime::{Builder, Runtime};

use crate::envelope::{Envelope, CODE_PROVIDER_UNAVAILABLE};
use crate::pump::{CODE_ABORTED, CODE_ENDPOINT_ERROR, REASON_CANCELLED};
use crate::request::CODE_UNSUPPORTED_FEATURE;
use crate::runner::{
    Failure, Launch, Runner, Turn, ANTHROPIC, CODEX, CODE_CREDENTIAL_EXPIRED, COPILOT,
};
use crate::state::State;
use crate::usage::{failure_code, CODE_CREDENTIAL_REJECTED};

const MAX_ERROR_BODY: usize = 64 * 1024;
const MAX_CHAT_ERROR_BODY: usize = 8 * 1024;
const COMPLETIONS_WIRE: &str = "openai-completions";
const ANTHROPIC_WIRE: &str = "anthropic-messages";
const CANCEL_POLL: Duration = Duration::from_millis(20);
const KIMI: &str = "kimi";
const GOOGLE_GEMINI_CLI_API: &str = "google-gemini-cli";
const OLLAMA_API: &str = "ollama";
const KIMI_USER_AGENT: &str = "claude-code/0.1.0";

enum Wire {
    Anthropic,
    Responses,
    Azure,
    Google,
    Ollama,
    Completions,
}

fn wire_of(api: &str) -> Option<Wire> {
    Some(match api {
        ANTHROPIC_WIRE => Wire::Anthropic,
        OPENAI_RESPONSES_API | OPENAI_CODEX_RESPONSES_API => Wire::Responses,
        AZURE_OPENAI_RESPONSES_API => Wire::Azure,
        GOOGLE_GENERATIVE_API | GOOGLE_GEMINI_CLI_API => Wire::Google,
        OLLAMA_API => Wire::Ollama,
        COMPLETIONS_WIRE => Wire::Completions,
        _ => return None,
    })
}

fn aborted() -> Failure {
    Failure::new(CODE_ABORTED, "the caller cancelled this inference")
}

fn held(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn copilot_headers(messages: &[Message]) -> Vec<(&'static str, &'static str)> {
    let initiator = match messages.last() {
        Some(Message::Assistant(_)) => "agent",
        _ => "user",
    };
    let mut headers = vec![
        ("user-agent", "GitHubCopilotChat/0.35.0"),
        ("editor-version", "vscode/1.107.0"),
        ("editor-plugin-version", "copilot-chat/0.35.0"),
        ("copilot-integration-id", "vscode-chat"),
        ("x-github-api-version", "2026-08-01"),
        ("openai-intent", "conversation-edits"),
        ("x-initiator", initiator),
    ];
    let has_image = messages.iter().any(|message| {
        let parts = match message {
            Message::User(UserContent::Parts(parts)) => parts,
            Message::ToolResult(result) => &result.parts,
            _ => return false,
        };
        parts
            .iter()
            .any(|part| matches!(part, ContentPart::Image(_)))
    });
    if has_image {
        headers.push(("copilot-vision-request", "true"));
    }
    headers
}

fn request_headers(
    wire: &Wire,
    provider: &str,
    conversation_id: &str,
    conversation: &Context,
    wire_headers: Vec<(String, String)>,
    extra: impl IntoIterator<Item = (String, String)>,
    session_header: Option<&str>,
) -> Vec<(String, String)> {
    let mut headers = vec![("content-type".into(), "application/json".into())];
    if !matches!(wire, Wire::Ollama) {
        headers.push(("accept".into(), "text/event-stream".into()));
    }
    for (name, value) in wire_headers {
        set(&mut headers, name, value, true);
    }
    if matches!(wire, Wire::Completions) && provider == COPILOT {
        for (name, value) in copilot_headers(&conversation.messages) {
            set(&mut headers, name.into(), value.into(), true);
        }
    }
    for (name, value) in extra {
        set(&mut headers, name, value, false);
    }
    if let Some(name) = session_header {
        set(&mut headers, name.to_owned(), conversation_id.into(), true);
    }
    let user_agent = if !matches!(wire, Wire::Anthropic) && provider == KIMI {
        Some(KIMI_USER_AGENT.to_owned())
    } else {
        session_header.map(|_| format!("oxap/{}", env!("CARGO_PKG_VERSION")))
    };
    if let Some(agent) = user_agent {
        set(&mut headers, "user-agent".into(), agent, true);
    }
    headers
}

impl Runner {
    pub fn stream(
        &self,
        launch: Launch,
        cancelled: &dyn Fn() -> bool,
        emit: &mut dyn FnMut(Envelope),
    ) {
        let Launch { state, turn } = launch;
        let now = self.clock();
        let outcome = self.transmit(turn, cancelled, &mut |event| {
            let pumped = held(&state).pump(&event, now());
            if let Ok(out) = pumped {
                out.into_iter().for_each(&mut *emit);
            }
        });
        let failure = outcome.err().unwrap_or_else(|| {
            Failure::new(
                CODE_PROVIDER_UNAVAILABLE,
                "the provider stream ended with no result",
            )
        });
        let mut state = held(&state);
        if !state.terminal {
            if let Ok(envelope) = state.failed(failure.code, &failure.message) {
                emit(envelope);
            }
        }
    }

    pub fn transmit(
        &self,
        turn: Turn,
        cancelled: &dyn Fn() -> bool,
        sink: &mut dyn FnMut(Event),
    ) -> Result<(), Failure> {
        let Turn {
            model,
            conversation,
            options,
            anthropic,
            responses,
            mut key,
            stored_oauth,
            headers: mut extra,
            session_id,
            max_retry_delay_ms,
        } = turn;
        let Some(wire) = wire_of(&model.api) else {
            let message = format!("this endpoint does not serve the {} wire", model.api);
            return Err(Failure::new(CODE_UNSUPPORTED_FEATURE, message));
        };
        if cancelled() {
            return Err(aborted());
        }
        let base_url = model.base_url.as_deref().unwrap_or_default();
        let url = match wire {
            Wire::Azure => azure_request_url(&model, &self.environment),
            Wire::Google => google_request_url(&model, &self.environment),
            Wire::Ollama => Some(ollama_request_url(&model, &self.environment, &key)),
            _ => self
                .catalog
                .request_url_for_wire(&model.provider, &model.api, base_url),
        };
        let Some(url) = url else {
            return Err(Failure::new(
                CODE_ENDPOINT_ERROR,
                "the endpoint has no request url for this wire",
            ));
        };
        let stored_copilot = stored_oauth && model.provider == COPILOT;
        let stored_codex = stored_oauth && model.provider == CODEX;
        let forwarded = self
            .catalog
            .oauth_origin(&model.provider)
            .and_then(|origin| origin.exact.first())
            .filter(|_| self.catalog.forwards_login_to(&model.provider, base_url));
        let credential_url = match forwarded {
            Some(catalogued) => catalogued.as_str(),
            None if stored_copilot => &url,
            None => base_url,
        };
        let mut account = self.codex_account_id.clone();
        let resolve_login = |rejected: Option<&str>| match model.provider.as_str() {
            CODEX if stored_codex => self
                .codex_credential
                .as_ref()
                .map(|renew| renew(credential_url, rejected)),
            COPILOT if stored_copilot => self
                .copilot_credential
                .as_ref()
                .map(|renew| renew(credential_url, rejected).map(|access| (access, None))),
            ANTHROPIC if stored_oauth => self
                .anthropic_credential
                .as_ref()
                .map(|renew| renew(credential_url, None).map(|access| (access, None))),
            _ => None,
        };
        let stored_key = key.clone();
        let login = resolve_login(None);
        let mut retry_rejected = (stored_copilot || stored_codex) && login.is_some();
        if let Some(login) = login {
            match login {
                _ if cancelled() => {
                    return Err(aborted());
                }
                Ok((access, account_id)) => {
                    self.rates.renew(&model.provider, &key, &access);
                    key = access;
                    account = account_id;
                }
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                    return Err(Failure::new(
                        CODE_CREDENTIAL_REJECTED,
                        "the endpoint does not match the stored OAuth login origin",
                    ));
                }
                Err(_) => {
                    return Err(Failure::new(
                        CODE_CREDENTIAL_EXPIRED,
                        if model.provider == COPILOT {
                            "could not renew the stored GitHub Copilot login"
                        } else {
                            "the stored credential could not be refreshed"
                        },
                    ));
                }
            }
        }
        if model.api == OPENAI_CODEX_RESPONSES_API {
            extra.retain(|name, _| !name.eq_ignore_ascii_case("version"));
            let version = self.codex_version.as_deref().unwrap_or("0.0.0");
            extra.insert("version".into(), version.into());
        }
        if stored_codex && model.api == OPENAI_CODEX_RESPONSES_API {
            if let Some(account) = account {
                extra.retain(|name, _| !name.eq_ignore_ascii_case("chatgpt-account-id"));
                extra.insert("chatgpt-account-id".into(), account);
            }
        }
        let bearer = || match key.is_empty() {
            true => Vec::new(),
            false => vec![("authorization".to_owned(), bearer_value(&key))],
        };
        let (body, wire_headers) = match wire {
            Wire::Anthropic => {
                let (body, _) = build_anthropic_body(&model, &conversation, &anthropic, &key);
                (body, build_anthropic_headers(&key, &[]))
            }
            Wire::Responses => {
                let responses = ResponsesOptions {
                    max_tokens: options.max_tokens,
                    ..responses
                };
                let body = build_responses_body(&model, &conversation, &responses);
                (body, bearer())
            }
            Wire::Azure => (
                build_azure_body(&model, &conversation, options.max_tokens),
                build_azure_headers(&key, &[]),
            ),
            Wire::Google => (
                build_google_body(&model, &conversation, &options),
                build_google_headers(&key, &[]),
            ),
            Wire::Ollama => (build_ollama_body(&model, &conversation, &options), bearer()),
            Wire::Completions => (build_openai_body(&model, &conversation, &options), bearer()),
        };
        let session_header = self.catalog.session_header(&model.provider, &model.api);
        let mut headers = request_headers(
            &wire,
            &model.provider,
            &conversation_id(session_id.as_deref(), &conversation),
            &conversation,
            wire_headers,
            extra,
            session_header,
        );
        if cancelled() {
            return Err(aborted());
        }
        let Ok(runtime) = Builder::new_current_thread().enable_all().build() else {
            return Err(Failure::new(
                CODE_ENDPOINT_ERROR,
                "the endpoint could not start its http client",
            ));
        };
        let clock = self.clock();
        let reports_rates = matches!(wire, Wire::Anthropic | Wire::Responses | Wire::Completions);
        let mut attempts = Attempts::new(
            max_retry_delay_ms.or(self.max_retry_delay_ms),
            self.max_rate_limit_retries,
        );
        let sent = loop {
            let sent = runtime.block_on(unless_cancelled(
                send(
                    &url,
                    body.to_string(),
                    &headers,
                    stored_copilot || stored_codex,
                ),
                cancelled,
            ));
            if let (Some(Ok(response)), true) = (&sent, reports_rates) {
                let headers = response
                    .headers()
                    .iter()
                    .filter_map(|(name, value)| Some((name.as_str(), value.to_str().ok()?)));
                self.rates.observe(&model.provider, &key, headers, clock());
            }
            if retry_rejected
                && matches!(&sent, Some(Ok(response)) if matches!(response.status().as_u16(), 401 | 403))
            {
                retry_rejected = false;
                if cancelled() {
                    break None;
                }
                match resolve_login(Some(&key)) {
                    _ if cancelled() => break None,
                    Some(Ok((access, account))) if access != key => {
                        set(
                            &mut headers,
                            "authorization".into(),
                            bearer_value(&access),
                            true,
                        );
                        if stored_codex && model.api == OPENAI_CODEX_RESPONSES_API {
                            headers.retain(|(name, _)| {
                                !name.eq_ignore_ascii_case("chatgpt-account-id")
                            });
                            if let Some(account) = account {
                                headers.push(("chatgpt-account-id".into(), account));
                            }
                        }
                        for held in [&stored_key, &key] {
                            self.rates.renew(&model.provider, held, &access);
                        }
                        key = access;
                        continue;
                    }
                    Some(Ok(_)) | None => {}
                    Some(Err(_)) => {
                        return Err(Failure::new(
                            CODE_CREDENTIAL_REJECTED,
                            if stored_codex {
                                "could not renew the rejected Codex login"
                            } else {
                                "could not renew the rejected GitHub Copilot login"
                            },
                        ));
                    }
                }
            }
            let delay = match &sent {
                Some(Ok(response)) => {
                    let retry_after = response
                        .headers()
                        .get("retry-after")
                        .and_then(|value| value.to_str().ok())
                        .and_then(|value| retry_after_millis(value, clock().max(0) as u64));
                    attempts.after_status(response.status().as_u16(), retry_after, jitter())
                }
                Some(Err(_)) if !cancelled() => attempts.after_transport_error(),
                _ => None,
            };
            let Some(delay) = delay else {
                break sent;
            };
            let wait = {
                let _entered = runtime.enter();
                tokio::time::sleep(Duration::from_millis(delay))
            };
            let slept = runtime.block_on(unless_cancelled(wait, cancelled));
            if slept.is_none() {
                break None;
            }
        };
        let response = match sent {
            Some(Ok(response)) => response,
            None => {
                return Err(aborted());
            }
            Some(Err(_)) if cancelled() => {
                return Err(aborted());
            }
            Some(Err(error)) => {
                let message = format!("{} request failed: {error}", model.provider);
                return Err(Failure::new(failure_code(&message), message));
            }
        };
        let status = response.status().as_u16();
        let mut response = Body {
            response,
            runtime,
            cancelled,
            pending: Vec::new(),
        };
        let chat_completions = matches!(wire, Wire::Completions);
        let success = if chat_completions {
            status == 200
        } else {
            (200..300).contains(&status)
        };
        if !success {
            let read_limit = if chat_completions {
                MAX_CHAT_ERROR_BODY + 1
            } else {
                MAX_ERROR_BODY
            };
            let mut detail = Vec::new();
            let read = (&mut response)
                .take(read_limit as u64)
                .read_to_end(&mut detail);
            if chat_completions && (read.is_err() || detail.len() > MAX_CHAT_ERROR_BODY) {
                detail.clear();
            }
            let message = http_failure(&model, status, &detail);
            return Err(Failure::new(failure_code(&message), message));
        }
        let now = self.clock();
        let mut emit = |event: Event| {
            let event = match event {
                Event::Error { .. } if cancelled() => Event::Error {
                    reason: REASON_CANCELLED.into(),
                },
                event => event,
            };
            sink(event);
        };
        let clock = move || now();
        match wire {
            Wire::Anthropic => {
                let seen = Rc::new(RefCell::new(Vec::new()));
                let body = Recorded {
                    response,
                    seen: seen.clone(),
                };
                let raw = move || String::from_utf8_lossy(&seen.borrow()).into_owned();
                stream_anthropic(model, &options, clock, body, cancelled, raw, &mut emit);
            }
            Wire::Responses => stream_responses(
                model, &options, None, clock, status, response, cancelled, &mut emit,
            ),
            Wire::Azure => stream_azure(
                model, &options, clock, status, response, cancelled, &mut emit,
            ),
            Wire::Google => stream_google(
                model, &options, clock, status, response, cancelled, &mut emit,
            ),
            Wire::Ollama => stream_ollama(
                model, &options, clock, status, response, cancelled, &mut emit,
            ),
            Wire::Completions => {
                stream_openai(model, &options, clock, response, cancelled, &mut emit)
            }
        }
        Ok(())
    }

    pub fn clock(&self) -> Arc<dyn Fn() -> i64 + Send + Sync> {
        self.now.clone().unwrap_or_else(|| {
            Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_millis() as i64)
            })
        })
    }
}

fn jitter() -> f64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos());
    f64::from(nanos % 1000) / 1000.0
}

async fn send(
    url: &str,
    body: String,
    headers: &[(String, String)],
    stay_on_origin: bool,
) -> reqwest::Result<Response> {
    let mut client = Client::builder();
    if stay_on_origin {
        client = client.redirect(reqwest::redirect::Policy::none());
    }
    let mut request = client.build()?.post(url).body(body);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    request.send().await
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

struct Body<'a> {
    response: Response,
    runtime: Runtime,
    cancelled: &'a dyn Fn() -> bool,
    pending: Vec<u8>,
}

impl Read for Body<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        while self.pending.is_empty() {
            let next = self
                .runtime
                .block_on(unless_cancelled(self.response.chunk(), self.cancelled));
            match next {
                None => return Err(std::io::Error::other(REASON_CANCELLED)),
                Some(Ok(None)) => return Ok(0),
                Some(Ok(Some(chunk))) => self.pending = chunk.to_vec(),
                Some(Err(error)) => return Err(std::io::Error::other(error)),
            }
        }
        let count = buffer.len().min(self.pending.len());
        buffer[..count].copy_from_slice(&self.pending[..count]);
        self.pending.drain(..count);
        Ok(count)
    }
}

async fn unless_cancelled<T>(
    future: impl Future<Output = T>,
    cancelled: &dyn Fn() -> bool,
) -> Option<T> {
    tokio::pin!(future);
    loop {
        tokio::select! {
            done = &mut future => return Some(done),
            _ = tokio::time::sleep(CANCEL_POLL) => if cancelled() {
                return None;
            },
        }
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
            with_output_limit_hint(anthropic_error_detail(body))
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

fn anthropic_error_detail(body: &[u8]) -> String {
    let Ok(Value::Object(root)) = serde_json::from_slice(body) else {
        return String::new();
    };
    let Some(Value::Object(error)) = root.get("error") else {
        return String::new();
    };
    match (text(error, "type"), text(error, "message")) {
        (_, "") => String::new(),
        ("", message) => format!(" ({message})"),
        (kind, message) => format!(" ({kind}: {message})"),
    }
}
