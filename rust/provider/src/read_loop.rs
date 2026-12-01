use std::io::Read;

use crate::anthropic_event::{parse_anthropic_event, AnthropicEvent};
use crate::anthropic_stream::AnthropicStream;
use crate::events::Event;
use crate::sse::SseParser;
use crate::stream::OpenAiStream;
use crate::types::{Model, StreamOptions};

pub const CANCELLED_REASON: &str = "request cancelled";
pub const READ_ERROR_REASON: &str = "read error";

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
    let pumped = pump(options, &now, body, &cancelled, &mut emit, |data, emit| {
        let alive = stream.push(data, &mut out);
        out.drain(..).for_each(emit);
        alive
    });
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
    let mut stream = AnthropicStream::new(model, now.clone());
    emit(stream.start());
    let mut out = Vec::new();
    let pumped = pump(options, &now, body, &cancelled, &mut emit, |data, emit| {
        let alive = stream.push(data, &mut out);
        out.drain(..).for_each(emit);
        alive
    });
    let Some(mut parser) = pumped else {
        return;
    };
    let tail = match parser.feed(b"\n\n") {
        Ok(tail) => tail,
        Err(failure) => {
            emit(error(&failure.to_string()));
            return;
        }
    };
    for event in tail {
        if let Some(AnthropicEvent::ApiError(reason)) = parse_anthropic_event(&event.data) {
            emit(Event::Error { reason });
            return;
        }
    }
    stream.finish(&raw_body(), &mut out);
    out.into_iter().for_each(emit);
}

fn pump<E: FnMut(Event)>(
    options: &StreamOptions,
    now: &impl Fn() -> i64,
    mut body: impl Read,
    cancelled: &impl Fn() -> bool,
    emit: &mut E,
    mut push: impl FnMut(&str, &mut E) -> bool,
) -> Option<SseParser> {
    let mut parser = SseParser::new();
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
            emit(error(CANCELLED_REASON));
            return None;
        }
        let read = match body.read(&mut buffer) {
            Ok(0) => return Some(parser),
            Ok(read) => read,
            Err(_) => {
                emit(error(READ_ERROR_REASON));
                return None;
            }
        };
        let events = match parser.feed(&buffer[..read]) {
            Ok(events) => events,
            Err(failure) => {
                emit(error(&failure.to_string()));
                return None;
            }
        };
        for event in events {
            if cancelled() {
                emit(error(CANCELLED_REASON));
                return None;
            }
            if !push(&event.data, emit) {
                return None;
            }
        }
    }
}

fn error(reason: &str) -> Event {
    Event::Error {
        reason: reason.to_owned(),
    }
}
