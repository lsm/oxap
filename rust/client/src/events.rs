use std::collections::HashSet;
use std::fmt;
use std::io::BufReader;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use oxap_protocol::{Envelope, EnvelopeType, RunId};
use reqwest::blocking::Response;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::client::{query_escape, Error, ServerError, Session};
use crate::sse::{Frame, Frames};

#[derive(Debug)]
pub enum StreamError {
    Disconnect {
        run_id: RunId,
        last_sequence: u64,
        cause: String,
    },
    Malformed(String),
    DuplicateSequence {
        run_id: RunId,
        sequence: u64,
    },
    SequenceGap {
        run_id: RunId,
        expected: u64,
        observed: u64,
    },
    Overflow {
        run_id: RunId,
        last_sequence: u64,
        message: String,
    },
    ReplayGap {
        run_id: RunId,
        requested_after: u64,
        oldest_available: u64,
        latest_available: u64,
        message: String,
    },
    ResumeMismatch {
        after_sequence: u64,
        expected_run_id: RunId,
        observed_run_id: RunId,
        observed_sequence: u64,
    },
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disconnect { run_id, last_sequence, cause } => write!(f, "client: event stream disconnected after sequence {last_sequence} (run {run_id}): {cause}"),
            Self::Malformed(detail) => write!(f, "client: malformed event stream frame: {detail}"),
            Self::DuplicateSequence { run_id, sequence } => write!(f, "client: duplicate sequence {sequence} in run {run_id}"),
            Self::SequenceGap { run_id, expected, observed } => write!(f, "client: run {run_id} skipped from sequence {expected} to {observed}"),
            Self::Overflow { run_id, last_sequence, .. } => write!(f, "client: event stream overflowed behind sequence {last_sequence} (run {run_id}); resume with a cursor after it"),
            Self::ReplayGap { requested_after, oldest_available, latest_available, .. } => write!(f, "client: replay cursor {requested_after} expired (retained {oldest_available} through {latest_available}); resume at or after {}", oldest_available.saturating_sub(1)),
            Self::ResumeMismatch { after_sequence, expected_run_id, observed_run_id, observed_sequence } => write!(f, "client: replay after sequence {after_sequence} continued run {observed_run_id} at sequence {observed_sequence}, want run {expected_run_id} at {}", after_sequence + 1),
        }
    }
}

pub struct EventStream {
    session: Session,
    frames: Option<Frames<BufReader<Response>>>,
    run_id: RunId,
    last_seq: u64,
    terminal: bool,
    start_after: Option<u64>,
    connected: bool,
    speculated: bool,
    resumed: bool,
    delivered: usize,
    empty_cycles: u32,
}

impl fmt::Debug for EventStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventStream")
            .field("session", &self.session)
            .field("run_id", &self.run_id)
            .field("last_seq", &self.last_seq)
            .finish_non_exhaustive()
    }
}

impl Session {
    pub fn events(&self) -> Result<EventStream, Error> {
        EventStream::open(self, RunId::default(), None)
    }

    pub fn events_after(&self, run_id: RunId, after: u64) -> Result<EventStream, Error> {
        EventStream::open(self, run_id, Some(after))
    }

    fn event_response(&self, after: Option<u64>, run: &RunId) -> Result<Response, Error> {
        let what = format!("stream session {} events", self.id());
        let mut path = self.path("/events");
        if let Some(after) = after {
            path.push_str(&format!("?after={after}"));
            if !run.as_str().is_empty() {
                path.push_str(&format!("&run_id={}", query_escape(run.as_str())));
            }
        }
        let mut request = self
            .client()
            .request(reqwest::Method::GET, &path)
            .header("Accept", "text/event-stream")
            .timeout(Duration::from_secs(u32::MAX.into()));
        if let Some(after) = after {
            request = request.header("Last-Event-ID", after.to_string());
        }
        let response = request
            .send()
            .map_err(|err| Error::Transport(format!("client: {what}: {err}")))?;
        let status = response.status().as_u16();
        let refused = |message: String| {
            Err(Error::Server(Box::new(ServerError {
                status,
                message,
                ..ServerError::default()
            })))
        };
        if status != 200 {
            let body = response.bytes().map(|b| b.to_vec()).unwrap_or_default();
            self.client().failure_error(status, &body)?;
            return refused(format!(
                "event stream returned status {status}, want 200 OK"
            ));
        }
        let content_type = response
            .headers()
            .get("Content-Type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let media = content_type.split(';').next().unwrap_or("").trim();
        if !media.eq_ignore_ascii_case("text/event-stream") {
            return refused(format!(
                "event stream content type {content_type:?}, want text/event-stream"
            ));
        }
        Ok(response)
    }
}

const MAX_EMPTY_CYCLES: u32 = 3;

impl EventStream {
    fn open(session: &Session, run_id: RunId, start_after: Option<u64>) -> Result<Self, Error> {
        let mut stream = Self {
            session: session.clone(),
            frames: None,
            run_id,
            last_seq: start_after.unwrap_or(0),
            terminal: false,
            start_after,
            connected: false,
            speculated: false,
            resumed: false,
            delivered: 0,
            empty_cycles: 0,
        };
        stream.connect()?;
        Ok(stream)
    }

    fn cursor(&self) -> (Option<u64>, bool) {
        match self.start_after {
            _ if self.connected && !self.run_id.as_str().is_empty() => (Some(self.last_seq), false),
            Some(after) => (Some(after), false),
            None if self.connected && !self.speculated => (Some(0), true),
            None => (None, false),
        }
    }

    fn connect(&mut self) -> Result<(), Error> {
        let mut backoff = Duration::ZERO;
        loop {
            let (after, speculative) = self.cursor();
            match self.session.event_response(after, &self.run_id) {
                Ok(response) => {
                    self.frames = Some(Frames::new(BufReader::new(response)));
                    self.connected = true;
                    self.resumed = after.is_some();
                    self.delivered = 0;
                    return Ok(());
                }
                Err(Error::Server(server)) if speculative && server.code == "no_run_to_resume" => {
                    self.speculated = true;
                }
                Err(Error::Transport(cause)) if self.connected => {
                    self.empty_cycles += 1;
                    if self.empty_cycles >= MAX_EMPTY_CYCLES {
                        return Err(self.lost(&cause));
                    }
                    backoff = (backoff * 2).clamp(INITIAL_BACKOFF, MAX_BACKOFF);
                    std::thread::sleep(backoff);
                }
                Err(err) => return Err(err),
            }
        }
    }

    fn resume(&mut self, cause: &str) -> Result<(), Error> {
        self.frames = None;
        if self.session.client().strict_resume {
            return Err(self.lost(cause));
        }
        self.empty_cycles = if self.delivered == 0 {
            self.empty_cycles + 1
        } else {
            0
        };
        if self.empty_cycles >= MAX_EMPTY_CYCLES {
            return Err(self.lost(&format!(
                "reconnected {} times without receiving an event",
                self.empty_cycles
            )));
        }
        self.connect()
    }
}

const INITIAL_BACKOFF: Duration = Duration::from_millis(100);
const MAX_BACKOFF: Duration = Duration::from_secs(1);

impl Iterator for EventStream {
    type Item = Result<Envelope, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.terminal || self.frames.is_none() {
            self.frames = None;
            return None;
        }
        let result = self.poll();
        if result.is_err() {
            self.frames = None;
        }
        Some(result)
    }
}

impl EventStream {
    fn poll(&mut self) -> Result<Envelope, Error> {
        loop {
            let frame = match self.frames.as_mut().map(Frames::next_frame) {
                Some(Ok(Some(frame))) => frame,
                Some(Ok(None)) | None => {
                    self.resume("the server ended the stream")?;
                    continue;
                }
                Some(Err(err)) => {
                    self.resume(&err.to_string())?;
                    continue;
                }
            };
            let stream = |err: StreamError| Error::Stream(err);
            match frame.event.as_slice() {
                b"message" => {
                    let envelope = Envelope::parse(&frame.data).map_err(|err| {
                        stream(StreamError::Malformed(format!(
                            "message frame is not an envelope: {err}"
                        )))
                    })?;
                    self.session
                        .client()
                        .check_envelope(&envelope.envelope_type, &frame.data)?;
                    self.deliver(&envelope, &frame).map_err(stream)?;
                    self.session.steers.hold(&envelope);
                    return Ok(envelope);
                }
                b"oxap-overflow" => {
                    let signal: OverflowSignal = decode_signal(&frame.data)?;
                    return Err(stream(StreamError::Overflow {
                        run_id: RunId::new(signal.run_id),
                        last_sequence: signal.last_sequence,
                        message: signal.message,
                    }));
                }
                b"oxap-replay-gap" => {
                    let signal: GapSignal = decode_signal(&frame.data)?;
                    return Err(stream(StreamError::ReplayGap {
                        run_id: self.run_id.clone(),
                        requested_after: signal.requested_after,
                        oldest_available: signal.oldest_available,
                        latest_available: signal.latest_available,
                        message: signal.message,
                    }));
                }
                _ => continue,
            }
        }
    }

    fn lost(&self, cause: &str) -> Error {
        Error::Stream(StreamError::Disconnect {
            run_id: self.run_id.clone(),
            last_sequence: self.last_seq,
            cause: cause.to_owned(),
        })
    }

    fn deliver(&mut self, envelope: &Envelope, frame: &Frame) -> Result<(), StreamError> {
        if envelope.envelope_type == EnvelopeType::ENDPOINT_SHUTDOWN_STARTED
            && envelope.session_id.is_none()
            && envelope.run_id.is_none()
            && envelope.sequence.is_none()
        {
            return Ok(());
        }
        let malformed = |detail: String| Err(StreamError::Malformed(detail));
        let session = envelope.session_id.as_ref().map_or("", |id| id.as_str());
        if session != self.session.id().as_str() {
            return malformed(format!(
                "envelope for session {session:?} on the {:?} stream",
                self.session.id().as_str()
            ));
        }
        let run = envelope.run_id.clone().unwrap_or_default();
        payload_scope(envelope, session, run.as_str())?;
        let sequence = match envelope.sequence {
            Some(sequence) if sequence > 0 => sequence,
            _ => return malformed("event envelope carries no sequence".into()),
        };
        if let Some(id) = &frame.last_id {
            let id = String::from_utf8_lossy(id);
            let (named, numbered) = id.rsplit_once(':').unwrap_or(("", &id));
            if id.starts_with(':') {
                return malformed(format!(
                    "frame id {id:?} is not a sequence: the run before the colon is empty"
                ));
            }
            match numbered.parse::<u64>() {
                Err(err) => return malformed(format!("frame id {id:?} is not a sequence: {err}")),
                Ok(numbered) if numbered != sequence => {
                    return malformed(format!(
                        "frame id {numbered} disagrees with envelope sequence {sequence}"
                    ))
                }
                Ok(_) if !named.is_empty() && named != run.as_str() => {
                    return malformed(format!(
                        "frame id names run {named:?}, envelope {:?}",
                        run.as_str()
                    ))
                }
                Ok(_) => {}
            }
        }
        if run.as_str().is_empty() && envelope.envelope_type.as_str().starts_with("session.") {
            self.delivered += 1;
            return Ok(());
        }
        let resumed = std::mem::take(&mut self.resumed);
        if resumed && !self.run_id.as_str().is_empty() && run != self.run_id {
            return Err(StreamError::ResumeMismatch {
                after_sequence: self.last_seq,
                expected_run_id: self.run_id.clone(),
                observed_run_id: run,
                observed_sequence: sequence,
            });
        }
        if resumed && sequence != self.last_seq + 1 {
            return Err(StreamError::SequenceGap {
                run_id: run,
                expected: self.last_seq + 1,
                observed: sequence,
            });
        }
        let terminal = [
            EnvelopeType::RUN_COMPLETED,
            EnvelopeType::RUN_FAILED,
            EnvelopeType::RUN_CANCELLED,
        ]
        .contains(&envelope.envelope_type);
        if run != self.run_id && !resumed {
            if !self.run_id.as_str().is_empty() && sequence != 1 {
                return Err(StreamError::SequenceGap {
                    run_id: run,
                    expected: 1,
                    observed: sequence,
                });
            }
            self.last_seq = 0;
        }
        self.run_id = run.clone();
        self.terminal |= terminal;
        if self.last_seq > 0 && sequence <= self.last_seq {
            return Err(StreamError::DuplicateSequence {
                run_id: run,
                sequence,
            });
        }
        if self.last_seq > 0 && sequence != self.last_seq + 1 {
            return Err(StreamError::SequenceGap {
                run_id: run,
                expected: self.last_seq + 1,
                observed: sequence,
            });
        }
        self.last_seq = sequence;
        self.delivered += 1;
        Ok(())
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct OverflowSignal {
    run_id: String,
    last_sequence: u64,
    message: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct GapSignal {
    requested_after: u64,
    oldest_available: u64,
    latest_available: u64,
    message: String,
}

fn decode_signal<Signal: DeserializeOwned>(data: &[u8]) -> Result<Signal, Error> {
    serde_json::from_slice::<Map<String, Value>>(data)
        .and_then(|object| serde_json::from_value(Value::Object(object)))
        .map_err(|err| {
            Error::Stream(StreamError::Malformed(format!(
                "signal frame payload did not decode: {err}"
            )))
        })
}

fn payload_scope(envelope: &Envelope, session: &str, run: &str) -> Result<(), StreamError> {
    let Some(payload) = envelope
        .payload
        .as_ref()
        .and_then(|raw| serde_json::from_str::<Map<String, Value>>(raw.get()).ok())
    else {
        return Ok(());
    };
    let named = |key: &str| payload.get(key).map(|value| value.as_str().unwrap_or(""));
    let tool_call = envelope.tool_call_id.as_ref().map_or("", |id| id.as_str());
    let defect = match (named("session_id"), named("run_id"), named("tool_call_id")) {
        (Some(value), _, _) if value != session => ("session", value, session),
        (_, Some(value), _) if value != run => ("run", value, run),
        (_, _, Some(value)) if !tool_call.is_empty() && value != tool_call => {
            ("tool call", value, tool_call)
        }
        _ => return Ok(()),
    };
    let (what, value, scoped) = defect;
    Err(StreamError::Malformed(format!(
        "payload names {what} {value:?}, envelope {scoped:?}"
    )))
}

#[derive(Default)]
pub(crate) struct Steers {
    outstanding: Mutex<HashSet<String>>,
    settled: Condvar,
}

impl Steers {
    pub(crate) fn begin(&self, request: &str) {
        let mut outstanding = self
            .outstanding
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        outstanding.insert(request.to_owned());
    }

    pub(crate) fn end(&self, request: &str) {
        let mut outstanding = self
            .outstanding
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        outstanding.remove(request);
        self.settled.notify_all();
    }

    fn hold(&self, envelope: &Envelope) {
        let settles = [
            EnvelopeType::RUN_STEER_APPLIED,
            EnvelopeType::RUN_STEER_DROPPED,
        ];
        if !settles.contains(&envelope.envelope_type) {
            return;
        }
        let Some(request) = envelope
            .payload
            .as_ref()
            .and_then(|raw| serde_json::from_str::<Map<String, Value>>(raw.get()).ok())
            .and_then(|payload| payload.get("request_id")?.as_str().map(str::to_owned))
        else {
            return;
        };
        let outstanding = self
            .outstanding
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        drop(
            self.settled
                .wait_while(outstanding, |outstanding| outstanding.contains(&request))
                .unwrap_or_else(PoisonError::into_inner),
        );
    }
}
