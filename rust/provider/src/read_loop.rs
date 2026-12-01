use std::io::Read;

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
    mut body: impl Read,
    cancelled: impl Fn() -> bool,
    mut emit: impl FnMut(Event),
) {
    let mut stream = OpenAiStream::new(model, now.clone());
    emit(stream.start());
    let mut parser = SseParser::new();
    let mut buffer = vec![0; READ_BUFFER_BYTES];
    let mut last_ping = 0;
    let mut out = Vec::new();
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
            return;
        }
        let read = match body.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(_) => {
                emit(error(READ_ERROR_REASON));
                return;
            }
        };
        let events = match parser.feed(&buffer[..read]) {
            Ok(events) => events,
            Err(failure) => {
                emit(error(&failure.to_string()));
                return;
            }
        };
        for event in events {
            if cancelled() {
                emit(error(CANCELLED_REASON));
                return;
            }
            let alive = stream.push(&event.data, &mut out);
            out.drain(..).for_each(&mut emit);
            if !alive {
                return;
            }
        }
    }
    stream.finish(&mut out);
    out.into_iter().for_each(emit);
}

fn error(reason: &str) -> Event {
    Event::Error {
        reason: reason.to_owned(),
    }
}
