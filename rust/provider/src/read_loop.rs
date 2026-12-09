use std::io::Read;

use crate::anthropic_event::{parse_anthropic_event, AnthropicEvent};
use crate::anthropic_stream::{AnthropicFailure, AnthropicStream};
use crate::events::{AssistantMessage, Event};
use crate::google_stream::GoogleStream;
use crate::ollama_stream::OllamaStream;
use crate::responses::ServiceTier;
use crate::responses_stream::ResponsesStream;
use crate::sse::{SseError, SseParser};
use crate::stream::OpenAiStream;
use crate::types::{Model, StreamOptions};

pub const CANCELLED_REASON: &str = "request cancelled";
pub const READ_ERROR_REASON: &str = "read error";
pub const READ_FAILED_REASON: &str = "read failed";

const ERROR_BODY_BYTES: u64 = 8192;

const READ_BUFFER_BYTES: usize = 16 * 1024;

pub fn stream_openai(
    model: Model,
    options: &StreamOptions,
    now: impl Fn() -> i64 + Clone + 'static,
    body: impl Read,
    cancelled: impl Fn() -> bool,
    mut emit: impl FnMut(Event),
) {
    let mut stream = OpenAiStream::new(model, now.clone());
    emit(stream.start());
    let mut out = Vec::new();
    let pumped = pump_sse(
        options,
        &now,
        body,
        &cancelled,
        READ_ERROR_REASON,
        &mut emit,
        |data, emit| {
            let alive = stream.push(data, &mut out);
            out.drain(..).for_each(emit);
            alive
        },
    );
    if pumped.is_none() {
        return;
    }
    stream.finish(&mut out);
    out.into_iter().for_each(emit);
}

pub fn stream_ollama(
    model: Model,
    options: &StreamOptions,
    now: impl Fn() -> i64 + Clone + 'static,
    status: u16,
    body: impl Read,
    cancelled: impl Fn() -> bool,
    mut emit: impl FnMut(Event),
) {
    if status != 200 {
        emit(error(&ollama_failure(status, body)));
        return;
    }
    let mut stream = OllamaStream::new(model, now.clone());
    emit(stream.start());
    let mut line = Vec::new();
    let mut out = Vec::new();
    let pumped = pump(options, &now, body, &cancelled, &mut emit, |bytes, emit| {
        let mut rest = bytes;
        while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
            line.extend_from_slice(&rest[..end]);
            stream.push(&line, &mut out);
            line.clear();
            out.drain(..).for_each(&mut *emit);
            rest = &rest[end + 1..];
        }
        line.extend_from_slice(rest);
        Ok(())
    });
    if settle_legacy(pumped, READ_FAILED_REASON, &mut emit).is_none() {
        return;
    }
    stream.push(&line, &mut out);
    stream.finish(&mut out);
    out.into_iter().for_each(emit);
}

fn error_body(body: impl Read) -> Option<serde_json::Value> {
    let mut text = Vec::new();
    body.take(ERROR_BODY_BYTES + 1)
        .read_to_end(&mut text)
        .ok()
        .filter(|&read| read as u64 <= ERROR_BODY_BYTES)
        .and_then(|_| serde_json::from_slice(&text).ok())
}

fn ollama_failure(status: u16, body: impl Read) -> String {
    let detail = error_body(body)
        .and_then(|value| value.get("error")?.as_str().map(str::to_owned))
        .filter(|message| !message.is_empty())
        .map(|message| format!(" ({message})"))
        .unwrap_or_default();
    format!("ollama request failed: HTTP {status}{detail}")
}

fn describe(value: serde_json::Value) -> String {
    let field = |object: &serde_json::Value, key: &str| {
        object
            .get(key)
            .and_then(|found| found.as_str())
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let summary = match value.get("error") {
        Some(error @ serde_json::Value::Object(_)) => {
            match (field(error, "type"), field(error, "message")) {
                (Some(kind), Some(message)) => Some(format!("{kind}: {message}")),
                (kind, message) => message.or(kind),
            }
        }
        Some(error) => error
            .as_str()
            .filter(|text| !text.is_empty())
            .map(str::to_owned),
        None => field(&value, "detail").or_else(|| field(&value, "message")),
    };
    summary
        .map(|summary| with_output_limit_hint(format!(" ({summary})")))
        .unwrap_or_default()
}

pub fn error_detail(body: &[u8]) -> String {
    serde_json::from_slice(body)
        .map(describe)
        .unwrap_or_default()
}

pub fn with_output_limit_hint(detail: String) -> String {
    let limits = [
        "max_tokens",
        "max_completion_tokens",
        "max_output_tokens",
        "maxOutputTokens",
    ];
    if limits.iter().any(|limit| detail.contains(limit)) {
        detail + "; set this model's max_tokens in providers.json"
    } else {
        detail
    }
}

fn google_failure(status: u16, body: impl Read) -> String {
    let detail = error_body(body)
        .and_then(|value| {
            let error = value.get("error")?;
            let message = error.get("message")?.as_str().filter(|m| !m.is_empty())?;
            Some(match error.get("status").and_then(|s| s.as_str()) {
                Some(code) if !code.is_empty() => format!(" ({code}: {message})"),
                _ => format!(" ({message})"),
            })
        })
        .unwrap_or_default();
    format!("google request failed: HTTP {status}{detail}")
}

pub fn stream_google(
    model: Model,
    options: &StreamOptions,
    now: impl Fn() -> i64 + Clone + 'static,
    status: u16,
    body: impl Read,
    cancelled: impl Fn() -> bool,
    mut emit: impl FnMut(Event),
) {
    if status != 200 {
        emit(error(&google_failure(status, body)));
        return;
    }
    let mut stream = GoogleStream::new(model, now.clone());
    emit(stream.start());
    let mut out = Vec::new();
    let pumped = pump_sse(
        options,
        &now,
        body,
        &cancelled,
        READ_FAILED_REASON,
        &mut emit,
        |data, emit| {
            stream.push(data, &mut out);
            out.drain(..).for_each(emit);
            true
        },
    );
    if pumped.is_none() {
        return;
    }
    stream.finish(&mut out);
    out.into_iter().for_each(emit);
}

pub fn stream_azure(
    model: Model,
    options: &StreamOptions,
    now: impl Fn() -> i64 + Clone + 'static,
    status: u16,
    body: impl Read,
    cancelled: impl Fn() -> bool,
    mut emit: impl FnMut(Event),
) {
    if status != 200 {
        emit(error(&refusal("azure", status, body)));
        return;
    }
    stream_responses(model, options, None, now, status, body, cancelled, emit);
}

fn refusal(label: &str, status: u16, body: impl Read) -> String {
    let detail = error_body(body).map(describe).unwrap_or_default();
    format!("{label} request failed: HTTP {status}{detail}")
}

#[allow(clippy::too_many_arguments)]
pub fn stream_responses(
    model: Model,
    options: &StreamOptions,
    tier: Option<ServiceTier>,
    now: impl Fn() -> i64 + Clone + 'static,
    status: u16,
    body: impl Read,
    cancelled: impl Fn() -> bool,
    mut emit: impl FnMut(Event),
) {
    if status != 200 {
        emit(error(&refusal(&model.provider, status, body)));
        return;
    }
    let mut stream = ResponsesStream::new(model, tier, now.clone());
    emit(stream.start());
    let mut out = Vec::new();
    let reason = READ_FAILED_REASON;
    let pumped = pump_sse(
        options,
        &now,
        body,
        &cancelled,
        reason,
        &mut emit,
        |data, emit| {
            stream.push(data, &mut out);
            out.drain(..).for_each(emit);
            true
        },
    );
    if pumped.is_none() {
        return;
    }
    stream.finish(&mut out);
    out.into_iter().for_each(emit);
}

pub fn stream_anthropic(
    model: Model,
    options: &StreamOptions,
    now: impl Fn() -> i64 + Clone + 'static,
    body: impl Read,
    cancelled: impl Fn() -> bool,
    raw_body: impl FnOnce() -> String,
    mut emit: impl FnMut(Event),
) {
    let stream = AnthropicStream::new(model, now.clone());
    emit(stream.start());
    let outcome = pump_anthropic(stream, options, &now, body, &cancelled, raw_body, &mut emit);
    emit(match outcome {
        Ok(message) => Event::Done { message },
        Err(failure) => failure
            .transport_event(READ_ERROR_REASON)
            .unwrap_or_else(AnthropicFailure::into_event),
    });
}

fn pump_anthropic<E: FnMut(Event)>(
    mut stream: AnthropicStream,
    options: &StreamOptions,
    now: &impl Fn() -> i64,
    body: impl Read,
    cancelled: &impl Fn() -> bool,
    raw_body: impl FnOnce() -> String,
    emit: &mut E,
) -> Result<AssistantMessage, PumpFailure<AnthropicFailure>> {
    let mut out = Vec::new();
    let mut parser = read_sse(options, now, body, cancelled, emit, |data, emit| {
        stream.apply(parse_anthropic_event(data), &mut out)?;
        out.drain(..).for_each(emit);
        Ok(())
    })?;
    for event in parser.feed(b"\n\n").map_err(PumpFailure::Sse)? {
        if let Some(AnthropicEvent::ApiError(reason)) = parse_anthropic_event(&event.data) {
            return Err(PumpFailure::Consumer(AnthropicFailure::Api(reason)));
        }
    }
    stream
        .finish_message(&raw_body())
        .map_err(PumpFailure::Consumer)
}

enum PumpFailure<F> {
    Cancelled,
    Read,
    Sse(SseError),
    Consumer(F),
}

impl<F> PumpFailure<F> {
    fn transport_event(self, read_error: &str) -> Result<Event, F> {
        Ok(match self {
            Self::Cancelled => error(CANCELLED_REASON),
            Self::Read => error(read_error),
            Self::Sse(failure) => Event::Error {
                reason: failure.to_string(),
            },
            Self::Consumer(failure) => return Err(failure),
        })
    }
}

fn settle_legacy<T>(
    result: Result<T, PumpFailure<()>>,
    read_error: &str,
    emit: &mut impl FnMut(Event),
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(failure) => {
            if let Ok(event) = failure.transport_event(read_error) {
                emit(event);
            }
            None
        }
    }
}

fn pump_sse<E: FnMut(Event)>(
    options: &StreamOptions,
    now: &impl Fn() -> i64,
    body: impl Read,
    cancelled: &impl Fn() -> bool,
    read_error: &str,
    emit: &mut E,
    mut push: impl FnMut(&str, &mut E) -> bool,
) -> Option<SseParser> {
    let result = read_sse(options, now, body, cancelled, emit, |data, emit| {
        push(data, emit).then_some(()).ok_or(())
    });
    settle_legacy(result, read_error, emit)
}

fn read_sse<E: FnMut(Event), F>(
    options: &StreamOptions,
    now: &impl Fn() -> i64,
    body: impl Read,
    cancelled: &impl Fn() -> bool,
    emit: &mut E,
    mut push: impl FnMut(&str, &mut E) -> Result<(), F>,
) -> Result<SseParser, PumpFailure<F>> {
    let mut parser = SseParser::new();
    pump(options, now, body, cancelled, emit, |bytes, emit| {
        for event in parser.feed(bytes).map_err(PumpFailure::Sse)? {
            if cancelled() {
                return Err(PumpFailure::Cancelled);
            }
            push(&event.data, emit).map_err(PumpFailure::Consumer)?;
        }
        Ok(())
    })?;
    Ok(parser)
}

fn pump<E: FnMut(Event), F>(
    options: &StreamOptions,
    now: &impl Fn() -> i64,
    mut body: impl Read,
    cancelled: &impl Fn() -> bool,
    emit: &mut E,
    mut feed: impl FnMut(&[u8], &mut E) -> Result<(), PumpFailure<F>>,
) -> Result<(), PumpFailure<F>> {
    let mut buffer = vec![0; READ_BUFFER_BYTES];
    let mut last_ping = 0;
    loop {
        if options.ping_millis > 0 {
            let at = now();
            if at - last_ping >= options.ping_millis {
                emit(Event::Keepalive);
                last_ping = at;
            }
        }
        if cancelled() {
            return Err(PumpFailure::Cancelled);
        }
        let read = body.read(&mut buffer).map_err(|_| PumpFailure::Read)?;
        if read == 0 {
            return Ok(());
        }
        feed(&buffer[..read], emit)?;
    }
}

fn error(reason: &str) -> Event {
    Event::Error {
        reason: reason.to_owned(),
    }
}
