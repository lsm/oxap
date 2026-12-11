use std::fmt;
use std::io::{BufRead, Write};
use std::sync::Arc;

use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::Value;

use oxap_protocol::{PROTOCOL, RETIRED_PROTOCOL, RETIRED_VERSION, VERSION};

use crate::live::block_on;
use crate::{Hub, HubError, HubSession, Subscription};

pub const DEFAULT_FRAME_LIMIT: usize = (16 << 20) + (2 << 20);

pub const MIN_FRAME_LIMIT: usize = 256;

const MESSAGE_LIMIT: usize = 300;

const PARAMS: [&str; 9] = [
    "adapter",
    "session_id",
    "run_id",
    "after",
    "request",
    "cursor",
    "limit",
    "subscription",
    "allow_degraded_features",
];

#[derive(Clone, Debug)]
pub struct StdioOptions {
    pub frame_limit: usize,
    pub max_subscriptions: usize,
    pub max_ops: usize,
}

pub const DEFAULT_MAX_SUBSCRIPTIONS: usize = 64;

impl Default for StdioOptions {
    fn default() -> Self {
        Self {
            frame_limit: DEFAULT_FRAME_LIMIT,
            max_subscriptions: DEFAULT_MAX_SUBSCRIPTIONS,
            max_ops: DEFAULT_MAX_OPS,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StdioError {
    #[error(
        "servestdio: frame limit {0} is below the 256-byte minimum a correlated refusal needs"
    )]
    FrameLimit(usize),
    #[error("line {line} is not a valid request: {detail}")]
    MalformedLine { line: usize, detail: String },
    #[error("servestdio: encoded line exceeds the frame limit")]
    LineTooLarge,
    #[error("servestdio: requests read before the host's end were dropped unserved")]
    RequestsDropped,
    #[error("servestdio: shutdown outlived its bounded window; the stalled stage was abandoned")]
    ShutdownStalled,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Default)]
pub(crate) struct Request {
    pub(crate) id: i64,
    pub(crate) op: String,
    pub(crate) session_id: String,
    pub(crate) request: Option<Box<RawValue>>,
    pub(crate) run_id: String,
    pub(crate) adapter: String,
    pub(crate) cursor: String,
    pub(crate) limit: Option<i64>,
    pub(crate) subscription: Option<i64>,
    pub(crate) allow_degraded_features: Vec<String>,
    pub(crate) after: Option<Box<RawValue>>,
    pub(crate) present: Vec<String>,
}

#[derive(Serialize)]
pub(crate) struct WireError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) details: Option<Value>,
}

#[derive(Serialize)]
struct Response<'a> {
    id: i64,
    ok: bool,
    result: &'a RawValue,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<WireError>,
}

pub const WRITE_QUEUE: usize = 256;

pub const SHUTDOWN_WINDOW: std::time::Duration = std::time::Duration::from_secs(5);

type Lines = std::sync::mpsc::SyncSender<(Vec<u8>, bool)>;

#[derive(Clone)]
pub struct Signals {
    hub: Hub,
    stopping: Arc<std::sync::RwLock<Stopping>>,
    seen: Arc<std::sync::atomic::AtomicUsize>,
    ended: Arc<std::sync::atomic::AtomicBool>,
    abandoned: Arc<std::sync::atomic::AtomicBool>,
}

impl Signals {
    pub fn new(hub: &Hub) -> Self {
        Self {
            hub: hub.clone(),
            stopping: Arc::default(),
            seen: Arc::default(),
            ended: Arc::default(),
            abandoned: Arc::default(),
        }
    }

    pub fn signal(&self, count: usize) -> Option<oxap_protocol::EndpointShutdownResponse> {
        use oxap_protocol::ShutdownMode;
        use std::sync::atomic::Ordering;
        if count > 2 {
            self.abandoned.store(true, Ordering::SeqCst);
            return None;
        }
        let mut stopping = self
            .stopping
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.seen.fetch_max(count, Ordering::SeqCst) >= count {
            return None;
        }
        let wanted = if count >= 2 || stopping.mode == Some(ShutdownMode::FORCE) {
            ShutdownMode::FORCE
        } else {
            ShutdownMode::GRACEFUL
        };
        let request = Request {
            request: serde_json::value::to_raw_value(&serde_json::json!({ "mode": wanted })).ok(),
            ..Request::default()
        };
        let (answer, finished) = shutdown(&self.hub, &request, &mut stopping);
        if finished {
            self.ended.store(true, Ordering::SeqCst);
        }
        let answer = serde_json::from_value(answer.ok()?).ok()?;
        (stopping.mode == Some(wanted)).then_some(answer)
    }
}

pub fn serve(
    hub: &Hub,
    input: impl BufRead + Send + 'static,
    output: impl Write + Send + 'static,
    options: &StdioOptions,
) -> Result<(), StdioError> {
    serve_signalled(&Signals::new(hub), input, output, options)
}

pub fn serve_signalled(
    signals: &Signals,
    input: impl BufRead + Send + 'static,
    mut output: impl Write + Send + 'static,
    options: &StdioOptions,
) -> Result<(), StdioError> {
    let hub = &signals.hub;
    if options.frame_limit < MIN_FRAME_LIMIT {
        return Err(StdioError::FrameLimit(options.frame_limit));
    }
    let (writer, queue) = std::sync::mpsc::sync_channel::<(Vec<u8>, bool)>(WRITE_QUEUE);
    let (drained, written) = std::sync::mpsc::channel();
    let tally = Arc::new(Tally::default());
    let writing = tally.clone();
    std::thread::spawn(move || {
        for (line, refusal) in queue {
            if writing.abandoned.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let wrote = output
                .write_all(&line)
                .and_then(|()| output.write_all(b"\n"))
                .and_then(|()| output.flush());
            if wrote.is_err() {
                break;
            }
            if refusal {
                writing
                    .delivered
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let _ = drained.send(());
    });
    let (read, frames) = std::sync::mpsc::sync_channel(0);
    let limit = options.frame_limit;
    std::thread::spawn(move || {
        let mut input = input;
        loop {
            let frame = read_frame(&mut input, limit);
            let more = matches!(frame, Ok(Some(_)));
            if read.send(frame).is_err() || !more {
                return;
            }
        }
    });
    let serving = Serving {
        hub: hub.clone(),
        writer,
        frame_limit: options.frame_limit,
        ids: Arc::default(),
        attached: Arc::default(),
        cap: match options.max_subscriptions {
            0 => DEFAULT_MAX_SUBSCRIPTIONS,
            cap => cap,
        },
        pumps: Arc::new(std::sync::Mutex::new(Some(Vec::new()))),
        stopping: signals.stopping.clone(),
        ended: signals.ended.clone(),
        abandoned: signals.abandoned.clone(),
        inflight: Arc::new(Inflight::new(options.max_ops)),
        broken: Arc::default(),
        pending: Arc::default(),
        tally: tally.clone(),
    };
    let served = serve_lines(&serving, &frames);
    let deadline = std::time::Instant::now() + SHUTDOWN_WINDOW;
    let settled = serving.inflight.settle(deadline);
    let pumps = lock(&serving.pumps).take().unwrap_or_default();
    let served = match (served, lock(&serving.broken).take()) {
        (Ok(_), Some(err)) => Err(err),
        (served, _) => served,
    };
    let streaming = |pumps: &[Running]| {
        pumps
            .iter()
            .any(|pump| pump.attached.load(std::sync::atomic::Ordering::SeqCst) > 0)
    };
    if matches!(served, Ok(true)) {
        hub.end_subscriptions();
        while streaming(&pumps) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    for pump in &pumps {
        pump.canceller.cancel();
    }
    while streaming(&pumps) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    serving.flush_until(deadline);
    drop(serving);
    let drained = written
        .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
        .is_ok();
    if !drained {
        tally
            .abandoned
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
    let ended = if tally.undelivered() > 0 {
        Err(StdioError::RequestsDropped)
    } else if !settled || !drained {
        Err(StdioError::ShutdownStalled)
    } else {
        Ok(())
    };
    served.and(ended)
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) type Ids = std::sync::atomic::AtomicU64;

pub const DEFAULT_MAX_OPS: usize = 16;

const ADMISSION_BYTES: usize = MAX_ENVELOPE_BYTES;

struct Inflight {
    held: std::sync::Mutex<(usize, usize)>,
    settled: std::sync::Condvar,
    max_ops: usize,
}

impl Inflight {
    fn new(max_ops: usize) -> Self {
        Self {
            held: std::sync::Mutex::default(),
            settled: std::sync::Condvar::new(),
            max_ops: match max_ops {
                0 => DEFAULT_MAX_OPS,
                max => max,
            },
        }
    }

    fn offer(&self, size: usize) -> Result<(), String> {
        let mut held = lock(&self.held);
        let (ops, bytes) = *held;
        if ops == 0 || (ops < self.max_ops && bytes + size <= ADMISSION_BYTES) {
            *held = (ops + 1, bytes + size);
            return Ok(());
        }
        if ops >= self.max_ops {
            return Err(format!(
                "the frontend is already running {} operations",
                self.max_ops
            ));
        }
        Err(format!(
            "the requests already in flight fill the frontend's {ADMISSION_BYTES}-byte budget"
        ))
    }

    fn release(&self, size: usize) {
        let mut held = lock(&self.held);
        held.0 -= 1;
        held.1 -= size;
        if held.0 == 0 {
            self.settled.notify_all();
        }
    }

    fn settle(&self, deadline: std::time::Instant) -> bool {
        let mut held = lock(&self.held);
        while held.0 > 0 {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                return false;
            }
            held = self
                .settled
                .wait_timeout(held, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        true
    }
}

struct Running {
    id: i64,
    canceller: crate::Canceller,
    attached: Arc<std::sync::atomic::AtomicUsize>,
    stopped: Arc<std::sync::atomic::AtomicBool>,
}

type Pumps = std::sync::Mutex<Option<Vec<Running>>>;

#[derive(Clone)]
struct Serving {
    hub: Hub,
    writer: Lines,
    frame_limit: usize,
    ids: Arc<Ids>,
    attached: Arc<std::sync::atomic::AtomicUsize>,
    cap: usize,
    pumps: Arc<Pumps>,
    stopping: Arc<std::sync::RwLock<Stopping>>,
    ended: Arc<std::sync::atomic::AtomicBool>,
    abandoned: Arc<std::sync::atomic::AtomicBool>,
    inflight: Arc<Inflight>,
    broken: Arc<std::sync::Mutex<Option<StdioError>>>,
    pending: Arc<Held>,
    tally: Arc<Tally>,
}

type Held = std::sync::Mutex<std::collections::VecDeque<(Vec<u8>, bool)>>;

#[derive(Default)]
struct Tally {
    owed: std::sync::atomic::AtomicUsize,
    delivered: std::sync::atomic::AtomicUsize,
    abandoned: std::sync::atomic::AtomicBool,
}

impl Tally {
    fn undelivered(&self) -> usize {
        let owed = self.owed.load(std::sync::atomic::Ordering::SeqCst);
        owed.saturating_sub(self.delivered.load(std::sync::atomic::Ordering::SeqCst))
    }
}

type Frames = std::sync::mpsc::Receiver<Result<Option<Vec<u8>>, FrameError>>;

pub(crate) const DRAIN_POLL: std::time::Duration = std::time::Duration::from_millis(20);

#[derive(Default)]
pub(crate) struct Stopping {
    pub(crate) mode: Option<oxap_protocol::ShutdownMode>,
    pub(crate) draining: bool,
    pub(crate) announced: Option<oxap_protocol::Envelope>,
}

impl Stopping {
    fn graceful(&self) -> bool {
        self.mode == Some(oxap_protocol::ShutdownMode::GRACEFUL)
    }

    pub(crate) fn drained(hub: &Hub) -> bool {
        let runs = block_on(hub.nonterminal_runs());
        for run in runs
            .iter()
            .filter(|run| run.status == oxap_protocol::RunStatus::QUEUED)
        {
            block_on(hub.cancel_queued(run));
        }
        runs.is_empty()
    }
}

pub(crate) fn shutdown(hub: &Hub, request: &Request, stopping: &mut Stopping) -> (Answer, bool) {
    use oxap_protocol::{EndpointShutdownResponse, ShutdownMode, ShutdownOutcome};
    if let Err(refused) = request.only(&["request"]) {
        return (Err(refused), false);
    }
    let asked = match crate::asked_shutdown(request.request.as_deref()) {
        Ok(asked) => asked,
        Err(refused) => return (Err(wire("invalid_request", refused)), false),
    };
    let mut runs = block_on(hub.nonterminal_runs());
    let mode = match asked.or_else(|| stopping.mode.clone()) {
        Some(mode) => mode,
        None if !runs.is_empty() => {
            let choose = EndpointShutdownResponse {
                outcome: ShutdownOutcome::CHOOSE,
                active_runs: runs,
                ..EndpointShutdownResponse::default()
            };
            return (
                serde_json::to_value(&choose).map_err(|err| wire("internal", err)),
                false,
            );
        }
        None => ShutdownMode::GRACEFUL,
    };
    let began = stopping.mode != Some(ShutdownMode::FORCE) && stopping.mode.as_ref() != Some(&mode);
    if began {
        stopping.mode = Some(mode.clone());
    }
    let mut stopped = Vec::new();
    if stopping.graceful() {
        runs.retain(|run| {
            let dropped =
                run.status == oxap_protocol::RunStatus::QUEUED && block_on(hub.cancel_queued(run));
            if dropped {
                stopped.push(oxap_protocol::ShutdownQueuedRun {
                    session_id: run.session_id.clone(),
                    run_id: run.run_id.clone(),
                });
            }
            !dropped
        });
    }
    let finished = !(stopping.graceful() && !runs.is_empty());
    let outcome = if finished {
        ShutdownOutcome::STOPPING
    } else {
        stopping.draining = true;
        ShutdownOutcome::DRAINING
    };
    let (held, lost): (Vec<_>, Vec<_>) = stopped.into_iter().partition(|run| {
        hub.session(&run.session_id)
            .is_ok_and(|entry| entry.holds_queued())
    });
    if began {
        stopping.announced = hub.announce_shutdown(&oxap_protocol::EndpointShutdownStarted {
            mode,
            held: held.clone(),
            lost: lost.clone(),
        });
    }
    let answer = EndpointShutdownResponse {
        outcome,
        active_runs: runs,
        held,
        lost,
    };
    (
        serde_json::to_value(&answer).map_err(|err| wire("internal", err)),
        finished,
    )
}

fn emit(writer: &Lines, line: &[u8]) -> std::io::Result<()> {
    writer
        .send((line.to_vec(), false))
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::BrokenPipe, "the output closed"))
}

fn serve_lines(serving: &Serving, frames: &Frames) -> Result<bool, StdioError> {
    let mut number = 0;
    loop {
        if let Some(err) = lock(&serving.broken).take() {
            return Err(err);
        }
        number += 1;
        let malformed = |detail: String| StdioError::MalformedLine {
            line: number,
            detail,
        };
        let Some(frame) = serving.next_frame(frames) else {
            return Ok(false);
        };
        let Some(frame) = frame.map_err(|err| match err {
            FrameError::Defect(detail) => malformed(detail),
            FrameError::Io(err) => StdioError::Io(err),
        })?
        else {
            let Some(stopping) = serving.read_stopping() else {
                return Ok(false);
            };
            return Ok(stopping.draining && stopping.graceful());
        };
        let request = decode_request(&frame).map_err(malformed)?;
        let size = frame.len();
        if let Err(why) = serving.inflight.offer(size) {
            let refused = wire("busy", format!("{why}; send this request again"));
            if let Some(line) = fitted(request.id, Err(refused), serving.frame_limit)? {
                serving.queue(line, true)?;
            }
            continue;
        }
        if request.op == "shutdown" {
            serving.inflight.release(size);
            let id = request.id;
            let Some((answer, finished)) = serving.shutdown_aside(request) else {
                return Ok(false);
            };
            if let Some(line) = fitted(id, answer, serving.frame_limit)? {
                serving.queue(line, false)?;
            }
            if finished {
                let Some(stopping) = serving.read_stopping() else {
                    return Ok(false);
                };
                return Ok(stopping.draining && stopping.graceful());
            }
            continue;
        }
        let worker = serving.clone();
        std::thread::spawn(move || {
            if let Err(err) = worker.answer(&request) {
                lock(&worker.broken).get_or_insert(err);
            }
            worker.inflight.release(size);
        });
    }
}

impl Serving {
    fn queue(&self, line: Vec<u8>, refusal: bool) -> Result<(), StdioError> {
        if refusal {
            self.tally
                .owed
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        let line = (line, refusal);
        self.flush()?;
        let mut pending = lock(&self.pending);
        if pending.is_empty() {
            match self.writer.try_send(line) {
                Ok(()) => return Ok(()),
                Err(std::sync::mpsc::TrySendError::Full(line)) => pending.push_back(line),
                Err(std::sync::mpsc::TrySendError::Disconnected(line)) => {
                    pending.push_back(line);
                    return Err(StdioError::Io(std::io::Error::new(
                        std::io::ErrorKind::BrokenPipe,
                        "the output closed",
                    )));
                }
            }
        } else {
            pending.push_back(line);
        }
        if pending.len() > WRITE_QUEUE {
            return Err(StdioError::RequestsDropped);
        }
        Ok(())
    }

    fn flush(&self) -> Result<(), StdioError> {
        let mut pending = lock(&self.pending);
        while let Some(line) = pending.pop_front() {
            match self.writer.try_send(line) {
                Ok(()) => {}
                Err(std::sync::mpsc::TrySendError::Full(line)) => {
                    pending.push_front(line);
                    break;
                }
                Err(std::sync::mpsc::TrySendError::Disconnected(line)) => {
                    pending.push_front(line);
                    return Err(StdioError::Io(std::io::Error::new(
                        std::io::ErrorKind::BrokenPipe,
                        "the output closed",
                    )));
                }
            }
        }
        Ok(())
    }

    fn flush_until(&self, deadline: std::time::Instant) {
        while self.flush().is_ok()
            && !lock(&self.pending).is_empty()
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn read_stopping(&self) -> Option<std::sync::RwLockReadGuard<'_, Stopping>> {
        wait_stopping(&self.abandoned, &self.stopping, std::sync::RwLock::try_read)
    }

    fn shutdown_aside(&self, request: Request) -> Option<(Answer, bool)> {
        let hub = self.hub.clone();
        let stopping = self.stopping.clone();
        let abandoned = self.abandoned.clone();
        let (sent, answered) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Some(mut stopping) =
                wait_stopping(&abandoned, &stopping, std::sync::RwLock::try_write)
            {
                let _ = sent.send(shutdown(&hub, &request, &mut stopping));
            }
        });
        loop {
            match answered.recv_timeout(DRAIN_POLL) {
                Ok(answer) => return Some(answer),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if self.abandoned.load(std::sync::atomic::Ordering::SeqCst) {
                        return None;
                    }
                    let _ = self.flush();
                }
            }
        }
    }
}

fn wait_stopping<'a, G>(
    abandoned: &std::sync::atomic::AtomicBool,
    stopping: &'a std::sync::RwLock<Stopping>,
    take: impl Fn(&'a std::sync::RwLock<Stopping>) -> std::sync::TryLockResult<G>,
) -> Option<G> {
    loop {
        if abandoned.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        match take(stopping) {
            Ok(stopping) => return Some(stopping),
            Err(std::sync::TryLockError::Poisoned(stopping)) => return Some(stopping.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                #[cfg(test)]
                if let Some(contended) = lock(&tests::CONTENDED).take() {
                    let _ = contended.send(());
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }
}

impl Serving {
    fn next_frame(&self, frames: &Frames) -> Option<Result<Option<Vec<u8>>, FrameError>> {
        loop {
            if self.abandoned.load(std::sync::atomic::Ordering::SeqCst) {
                return None;
            }
            let draining = match self.stopping.try_read() {
                Ok(stopping) => stopping.draining,
                Err(std::sync::TryLockError::Poisoned(stopping)) => stopping.into_inner().draining,
                Err(std::sync::TryLockError::WouldBlock) => false,
            };
            if self.ended.load(std::sync::atomic::Ordering::SeqCst)
                || (draining && Stopping::drained(&self.hub))
            {
                return Some(Ok(None));
            }
            match frames.recv_timeout(DRAIN_POLL) {
                Ok(frame) => return Some(frame),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let _ = self.flush();
                }
            }
        }
    }

    fn register(&self, pump: &Pump) -> bool {
        let mut pumps = lock(&self.pumps);
        let Some(pumps) = pumps.as_mut() else {
            return false;
        };
        pumps.push(Running {
            id: pump.id,
            canceller: pump.subscription.canceller(),
            attached: pump.attached(),
            stopped: pump._attached.stopped.clone(),
        });
        true
    }

    fn start(&self, pump: Pump) {
        let writer = self.writer.clone();
        let limit = self.frame_limit;
        std::thread::spawn(move || pump.run(&writer, limit));
    }

    fn unsubscribe(&self, request: &Request) -> Result<Value, WireError> {
        request.only(&["subscription"])?;
        let id = request.subscription.ok_or_else(|| {
            wire(
                "invalid_request",
                "subscription is the id of the request that started it",
            )
        })?;
        let ending: Vec<_> = lock(&self.pumps)
            .iter()
            .flatten()
            .filter(|pump| pump.id == id)
            .map(|pump| {
                pump.canceller.cancel();
                pump.stopped.clone()
            })
            .collect();
        let deadline = std::time::Instant::now() + SHUTDOWN_WINDOW;
        let all_stopped = || {
            ending
                .iter()
                .all(|stopped| stopped.load(std::sync::atomic::Ordering::SeqCst))
        };
        while !all_stopped() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        if let Some(pumps) = lock(&self.pumps).as_mut() {
            pumps.retain(|pump| {
                pump.id != id || !pump.stopped.load(std::sync::atomic::Ordering::SeqCst)
            });
        }
        if !all_stopped() {
            return Err(wire(
                "busy",
                "the subscription has not stopped because its output is stalled; send this request again",
            ));
        }
        Ok(Value::Null)
    }

    fn answer(&self, request: &Request) -> Result<(), StdioError> {
        let admits = matches!(
            request.op.as_str(),
            "submit" | "open" | "work.start" | "work.send"
        );
        let _admitted = if admits {
            let stopping = self.read_stopping();
            if stopping
                .as_ref()
                .is_none_or(|stopping| stopping.mode.is_some())
            {
                let refused = wire(
                    "shutting_down",
                    "the endpoint is shutting down and admits no new work",
                );
                if let Some(line) = fitted(request.id, Err(refused), self.frame_limit)? {
                    emit(&self.writer, &line)?;
                }
                return Ok(());
            }
            stopping
        } else {
            None
        };
        let mut held = None;
        let (answer, pump) = if request.op == "open" {
            match open(
                &self.hub,
                request,
                &self.ids,
                || Attached::claim(&self.attached, self.cap),
                self.frame_limit,
            ) {
                Ok((answer, pump, opened)) => {
                    held = Some(opened);
                    (Ok(answer), pump)
                }
                Err(error) => (Err(error), None),
            }
        } else if request.op == "unsubscribe" {
            (self.unsubscribe(request), None)
        } else if request.op == "events" {
            match events(
                &self.hub,
                request,
                Attached::claim(&self.attached, self.cap),
            ) {
                Ok(pump) => (Ok(Value::Null), Some(pump)),
                Err(Subscribing::Refused(error)) => (Err(error), None),
                Err(Subscribing::Gap(gap)) => {
                    if let Some(line) = fitted(request.id, Ok(Value::Null), self.frame_limit)? {
                        emit(&self.writer, &line)?;
                    }
                    let full = GapLine {
                        event: "oxap-replay-gap",
                        id: request.id,
                        session_id: &request.session_id,
                        requested_after: gap.requested_after,
                        oldest_available: gap.oldest_available,
                        latest_available: gap.latest_available,
                        message: "requested replay cursor is no longer retained; resume with a cursor at or after oldest_available - 1",
                    };
                    let minimal = GapLine {
                        session_id: "",
                        message: "",
                        ..full
                    };
                    let fitting = [&full, &minimal].into_iter().find_map(|gap| {
                        serde_json::to_vec(gap)
                            .ok()
                            .filter(|line| line.len() <= self.frame_limit)
                    });
                    if let Some(line) = fitting {
                        emit(&self.writer, &line)?;
                    }
                    return Ok(());
                }
            }
        } else {
            (
                dispatch(&self.hub, request, &self.ids, self.frame_limit),
                None,
            )
        };
        let pump = pump.filter(|pump| self.register(pump));
        let published = publication(&self.hub, request);
        if let Some(line) = fitted(request.id, answer, self.frame_limit)? {
            emit(&self.writer, &line)?;
        }
        drop(published);
        drop(held);
        if let Some(pump) = pump {
            self.start(pump);
        }
        Ok(())
    }
}

enum Subscribing {
    Refused(WireError),
    Gap(oxap_adapter::ReplayGap),
}

impl From<WireError> for Subscribing {
    fn from(error: WireError) -> Self {
        Subscribing::Refused(error)
    }
}

pub(crate) struct Attached {
    count: Arc<std::sync::atomic::AtomicUsize>,
    stopped: Arc<std::sync::atomic::AtomicBool>,
}

impl Attached {
    pub(crate) fn claim(
        count: &Arc<std::sync::atomic::AtomicUsize>,
        cap: usize,
    ) -> Result<Self, WireError> {
        use std::sync::atomic::Ordering;
        let mut held = count.load(Ordering::SeqCst);
        while held < cap {
            match count.compare_exchange(held, held + 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => {
                    return Ok(Attached {
                        count: count.clone(),
                        stopped: Arc::default(),
                    })
                }
                Err(now) => held = now,
            }
        }
        Err(wire(
            "busy",
            format!("the frontend is already serving {cap} subscriptions; a subscription ends when the host unsubscribes it, at an overflow or stream failure, or when its session closes \u{2014} send this request again once one has"),
        ))
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        self.count.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        self.stopped
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

pub(crate) struct Pump {
    _attached: Attached,
    id: i64,
    entry: Arc<HubSession>,
    pub(crate) subscription: Subscription,
    resume_from: u64,
}

pub(crate) fn detailed(
    code: &'static str,
    message: impl fmt::Display,
    details: Value,
) -> WireError {
    WireError {
        code,
        message: trim(&message.to_string()),
        details: Some(details),
    }
}

pub(crate) fn refusal(err: &HubError) -> Option<WireError> {
    use oxap_adapter::Error;
    match err {
        HubError::StaleRevision { expected, current } => Some(detailed(
            "stale_capabilities",
            err,
            serde_json::json!({ "expected_revision": expected, "current_revision": current }),
        )),
        HubError::Adapter(Error::UnsupportedControl(control)) => {
            let mut details =
                serde_json::json!({ "feature": control.feature, "reason": control.reason });
            for (key, value) in [
                ("tool", &control.tool),
                ("field", &control.field),
                ("source", &control.source),
            ] {
                if !value.is_empty() {
                    details[key] = Value::String(value.clone());
                }
            }
            Some(detailed("unsupported_feature", err, details))
        }
        HubError::UnknownWithdrawal(_) => Some(wire("invalid_request", err)),
        HubError::Adapter(Error::InvalidSubmissionDetail(detail)) => {
            Some(wire("invalid_submission", detail))
        }
        HubError::Adapter(Error::DegradedControl(feature)) => Some(detailed(
            "capability_degraded",
            err,
            serde_json::json!({ "feature": feature }),
        )),
        HubError::Adapter(Error::InvalidSteerTarget { reason, .. }) => Some(detailed(
            "invalid_steer_target",
            err,
            serde_json::json!({ "reason": reason }),
        )),
        HubError::Adapter(Error::ModelNotFound(model)) => Some(detailed(
            "model_not_found",
            err,
            serde_json::json!({ "model_id": model }),
        )),
        _ => None,
    }
}

pub(crate) fn open(
    hub: &Hub,
    request: &Request,
    ids: &Ids,
    claim: impl FnOnce() -> Result<Attached, WireError>,
    limit: usize,
) -> Result<(Value, Option<Pump>, crate::Held), WireError> {
    request.only(&["adapter", "request"])?;
    if request.adapter.is_empty() {
        return Err(wire("invalid_request", "adapter is required"));
    }
    let envelope = gate_request(
        request.request.as_deref(),
        &[oxap_protocol::EnvelopeType::SESSION_OPEN_REQUEST],
    )?;
    let asked: oxap_protocol::SessionOpenRequest = payload(&envelope)?;
    let attached = asked.subscribe.then(claim).transpose()?;
    if hub.registry().lookup(&request.adapter).is_none() {
        return Err(wire(
            "unknown_adapter",
            format!("no adapter \"{}\"", trim(&request.adapter)),
        ));
    }
    let cited = envelope.capability_revision.clone().unwrap_or_default();
    let gated = block_on(async {
        let attaching = crate::attachment_gate(hub, &request.adapter, &cited, &asked).await?;
        let electing = crate::election_gate(hub, &request.adapter, &cited, &asked).await?;
        Ok::<String, HubError>(if electing.is_empty() {
            attaching
        } else {
            electing
        })
    })
    .map_err(|err| refusal(&err).unwrap_or_else(|| wire("probe_failed", err)))?;
    let tool_sources =
        crate::resolve_attachments(hub.registry(), &asked.tool_sources).map_err(|refused| {
            detailed(
                "unsupported_feature",
                &refused,
                serde_json::json!({
                    "feature": oxap_protocol::FEATURE_TOOL_SOURCES_ATTACH,
                    "reason": oxap_adapter::CONTROL_UNSATISFIABLE,
                    "source": refused.tool_source,
                }),
            )
        })?;
    let mut metadata = serde_json::Map::new();
    for (key, raw) in &asked.metadata {
        let value: Value = serde_json::from_str(raw.get()).map_err(|err| {
            wire(
                "invalid_payload",
                format!("metadata {:?}: {err}", trim(key)),
            )
        })?;
        metadata.insert(key.clone(), value);
    }
    let opening = oxap_adapter::OpenRequest {
        message: asked.message.clone(),
        session_id: asked.session_id.clone().unwrap_or_default(),
        participant: oxap_protocol::Participant {
            id: crate::DEFAULT_PARTICIPANT.into(),
            ..oxap_protocol::Participant::default()
        },
        metadata,
        tool_sources,
        tools: asked.tools.clone(),
        allow_degraded_features: asked.allow_degraded_features.clone(),
        reopen: asked.reopen,
        withdraw_held: asked.withdraw_held.clone(),
        reasoning_level: asked.reasoning_level.clone(),
        compaction_policy: asked.compaction_policy.clone(),
        tool_choice: asked.tool_choice.clone(),
        skill_choice: asked.skill_choice.clone(),
        ..oxap_adapter::OpenRequest::default()
    };
    let opened = block_on(hub.open(&request.adapter, opening)).map_err(open_refusal)?;
    let named = asked
        .session_id
        .as_ref()
        .is_some_and(|id| !id.as_str().is_empty());
    let pump = match attached {
        Some(attached) => match hub.subscribe(opened.session.id()) {
            Ok(subscription) => Some(Pump {
                id: request.id,
                entry: opened.session.clone(),
                subscription,
                resume_from: 0,
                _attached: attached,
            }),
            Err(err) => {
                let _ = block_on(opened.session.rollback());
                return Err(open_refusal(err));
            }
        },
        None => None,
    };
    let mut admitted_run = None;
    let state = match &asked.message {
        Some(message) => {
            let submitted = block_on(opened.session.submit(oxap_adapter::SubmitRequest {
                request: message.submit(opened.session.id().clone()),
                envelope_id: envelope.id.clone(),
            }));
            match submitted {
                Ok(admission) => {
                    admitted_run = admission
                        .run_id
                        .clone()
                        .filter(|_| admission.admission != oxap_protocol::Admission::STEERED);
                    crate::compound::with_admitted_run(
                        opened.state.clone(),
                        &admission,
                        &envelope.id,
                    )
                }
                Err(err) => {
                    drop(pump);
                    let _ = block_on(opened.session.rollback());
                    return Err(open_refusal(err));
                }
            }
        }
        None => opened.state.clone(),
    };
    let mut response = oxap_protocol::Envelope::new(
        oxap_protocol::EnvelopeType::SESSION_OPEN_RESPONSE,
        next_id(ids, "response"),
        &state,
    )
    .map_err(|err| wire("internal", err))?;
    response.in_reply_to = Some(envelope.id.clone());
    response.session_id = Some(opened.state.session_id.clone());
    response.capability_revision = if gated.is_empty() {
        envelope.capability_revision.clone()
    } else {
        Some(gated)
    };
    let answer = serde_json::to_value(&response).map_err(|err| wire("internal", err))?;
    let fits = response_line(request.id, Ok(answer.clone())).is_ok_and(|line| line.len() <= limit);
    if !fits {
        let outcome = if named && asked.message.is_none() {
            "the session is open under the session_id the request supplied"
        } else {
            drop(pump);
            if let Some(run) = &admitted_run {
                let _ = rollback_run(hub, &opened.session, run);
            }
            match block_on(opened.session.rollback()) {
                Ok(()) | Err(HubError::Adapter(oxap_adapter::Error::SessionClosed)) => {
                    "the session was rolled back"
                }
                Err(_) => "rolling the session back failed and it may still be live",
            }
        };
        return Err(wire(
            "response_too_large",
            format!("the open response exceeds the frame limit; {outcome}"),
        ));
    }
    Ok((answer, pump, opened.held))
}

fn open_refusal(err: HubError) -> WireError {
    {
        refusal(&err).unwrap_or_else(|| {
            wire(
                match &err {
                    HubError::UnknownAdapter(_) => "unknown_adapter",
                    HubError::SessionExists(_) => "session_exists",
                    HubError::UnknownSession(_)
                    | HubError::Adapter(oxap_adapter::Error::UnknownSession(_)) => {
                        "unknown_session"
                    }
                    HubError::ClosedAtOpen(_)
                    | HubError::SessionClosed(_)
                    | HubError::Adapter(oxap_adapter::Error::SessionClosed) => "session_closed",
                    HubError::Adapter(oxap_adapter::Error::InvalidRequest) => "invalid_request",
                    _ => "open_failed",
                },
                err,
            )
        })
    }
}

fn events(
    hub: &Hub,
    request: &Request,
    attached: Result<Attached, WireError>,
) -> Result<Pump, Subscribing> {
    request.only(&["session_id", "run_id", "after"])?;
    let entry = session(hub, &request.session_id)?;
    if entry.is_closed() {
        return Err(wire("session_closed", "the session is closed").into());
    }
    let after = match request.after.as_deref().map(RawValue::get) {
        Some(text) if text != "null" => Some(
            text.parse::<u64>()
                .ok()
                .filter(|_| text.bytes().all(|byte| byte.is_ascii_digit()))
                .ok_or_else(|| {
                    wire(
                        "invalid_cursor",
                        format!("cursor {:?} is not an unsigned sequence", trim(text)),
                    )
                })?,
        ),
        _ if !request.run_id.is_empty() => {
            return Err(wire(
                "invalid_cursor",
                "run_id names the run a cursor belongs to; it has no meaning without after",
            )
            .into())
        }
        _ => None,
    };
    let attached = attached?;
    let subscribed = match after {
        Some(after) => {
            let run = (!request.run_id.is_empty()).then(|| request.run_id.as_str().into());
            block_on(hub.subscribe_after(entry.id(), run, after))
        }
        None => hub.subscribe(entry.id()),
    };
    let subscription = subscribed.map_err(|err| match err {
        HubError::Adapter(oxap_adapter::Error::ReplayGap(gap)) => Subscribing::Gap(gap),
        err => Subscribing::Refused(wire(
            match &err {
                HubError::Adapter(oxap_adapter::Error::SessionClosed)
                | HubError::SessionClosed(_) => "session_closed",
                HubError::NoRunToResume => "no_run_to_resume",
                HubError::Adapter(oxap_adapter::Error::ReplayCursorFuture) => {
                    "replay_cursor_future"
                }
                HubError::Adapter(oxap_adapter::Error::RunNotFound) => "run_not_found",
                HubError::UnknownSession(_) => "unknown_session",
                _ => "internal",
            },
            err,
        )),
    })?;
    Ok(Pump {
        id: request.id,
        entry,
        subscription,
        resume_from: after.unwrap_or(0),
        _attached: attached,
    })
}

#[derive(Serialize)]
struct GapLine<'a> {
    event: &'static str,
    id: i64,
    #[serde(skip_serializing_if = "str::is_empty")]
    session_id: &'a str,
    requested_after: u64,
    oldest_available: u64,
    latest_available: u64,
    #[serde(skip_serializing_if = "str::is_empty")]
    message: &'static str,
}

#[derive(Serialize)]
struct Signal<'a> {
    event: &'static str,
    id: i64,
    #[serde(skip_serializing_if = "str::is_empty")]
    session_id: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    run_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sequence: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_sequence: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    joined_after: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    envelope: Option<&'a Value>,
    #[serde(skip_serializing_if = "str::is_empty")]
    message: &'static str,
}

impl Signal<'_> {
    fn bare(event: &'static str, id: i64) -> Self {
        Signal {
            event,
            id,
            session_id: "",
            run_id: "",
            sequence: None,
            last_sequence: None,
            joined_after: None,
            envelope: None,
            message: "",
        }
    }
}

impl Pump {
    fn send(&self, writer: &Lines, limit: usize, full: &Signal, minimal: &Signal) -> bool {
        for signal in [full, minimal] {
            if let Ok(line) = serde_json::to_vec(signal) {
                if line.len() <= limit {
                    return emit(writer, &line).is_ok();
                }
            }
        }
        false
    }

    fn attached(&self) -> Arc<std::sync::atomic::AtomicUsize> {
        self._attached.count.clone()
    }

    fn run(mut self, writer: &Lines, limit: usize) {
        let id = self.id;
        let session = self.entry.id().to_string();
        if let Some((run, joined)) = self.subscription.joined_at() {
            let full = Signal {
                session_id: &session,
                run_id: run.as_str(),
                joined_after: Some(joined),
                message: "the subscription begins after this sequence; resubscribe with a cursor at or before it to replay what preceded this point",
                ..Signal::bare("oxap-subscribed", id)
            };
            let minimal = Signal {
                joined_after: Some(joined),
                ..Signal::bare("oxap-subscribed", id)
            };
            if !self.send(writer, limit, &full, &minimal) {
                return;
            }
        }
        let mut delivered_run = oxap_protocol::RunId::default();
        let mut delivered = self.resume_from;
        loop {
            match block_on(futures_next(&mut self.subscription)) {
                Some(Ok(envelope)) => {
                    let sequence = envelope.run_id.as_ref().and(envelope.sequence);
                    let run = envelope.run_id.clone().unwrap_or_default();
                    let mut value = serde_json::to_value(&envelope).unwrap_or(Value::Null);
                    let line = Signal {
                        session_id: &session,
                        sequence,
                        envelope: Some(&value),
                        ..Signal::bare("envelope", id)
                    };
                    let fits = serde_json::to_vec(&line)
                        .ok()
                        .filter(|line| line.len() <= limit);
                    let Some(line) = fits else {
                        if envelope.envelope_type
                            == oxap_protocol::EnvelopeType::ENDPOINT_SHUTDOWN_STARTED
                        {
                            if let Some(payload) =
                                value.get_mut("payload").and_then(Value::as_object_mut)
                            {
                                payload.remove("held");
                                payload.remove("lost");
                                let short = Signal {
                                    session_id: &session,
                                    envelope: Some(&value),
                                    ..Signal::bare("envelope", id)
                                };
                                if let Ok(line) = serde_json::to_vec(&short) {
                                    if line.len() <= limit && emit(writer, &line).is_err() {
                                        return;
                                    }
                                }
                            }
                            continue;
                        }
                        if envelope.run_id.is_none() {
                            let kind = match delivered_run.as_str() {
                                "" => "oxap-stream-failed",
                                _ => "oxap-frame-limit",
                            };
                            let full = Signal {
                                session_id: &session,
                                run_id: delivered_run.as_str(),
                                sequence: Some(delivered),
                                message: "session event too large; read state, then resume the run if present",
                                ..Signal::bare(kind, id)
                            };
                            let minimal = Signal {
                                sequence: Some(delivered),
                                ..Signal::bare(kind, id)
                            };
                            self.send(writer, limit, &full, &minimal);
                            return;
                        }
                        let at = sequence.unwrap_or(delivered);
                        let full = Signal {
                            session_id: &session,
                            run_id: run.as_str(),
                            sequence: Some(at),
                            message: "envelope exceeds the frame limit; the subscription ended \u{2014} resume with a cursor after this sequence to continue past it",
                            ..Signal::bare("oxap-frame-limit", id)
                        };
                        let minimal = Signal {
                            sequence: Some(at),
                            ..Signal::bare("oxap-frame-limit", id)
                        };
                        self.send(writer, limit, &full, &minimal);
                        return;
                    };
                    if emit(writer, &line).is_err() {
                        return;
                    }
                    let Some(next) = sequence else {
                        continue;
                    };
                    if run != delivered_run {
                        delivered_run = run;
                        delivered = next;
                    } else {
                        delivered = delivered.max(next);
                    }
                }
                Some(Err(HubError::Overflow {
                    run_id,
                    last_sequence,
                })) => {
                    let full = Signal {
                        session_id: &session,
                        run_id: run_id.as_str(),
                        last_sequence: Some(last_sequence),
                        message: "event stream consumer fell behind; resume with a cursor after this sequence",
                        ..Signal::bare("oxap-overflow", id)
                    };
                    let minimal = Signal {
                        last_sequence: Some(last_sequence),
                        ..Signal::bare("oxap-overflow", id)
                    };
                    self.send(writer, limit, &full, &minimal);
                    return;
                }
                Some(Err(_)) => {
                    let full = Signal {
                        session_id: &session,
                        run_id: delivered_run.as_str(),
                        sequence: Some(delivered),
                        message: "the run's event stream failed; resume with a cursor after this sequence",
                        ..Signal::bare("oxap-stream-failed", id)
                    };
                    let minimal = Signal {
                        sequence: Some(delivered),
                        ..Signal::bare("oxap-stream-failed", id)
                    };
                    self.send(writer, limit, &full, &minimal);
                    return;
                }
                None => {
                    if self.entry.is_closed() {
                        let full = Signal {
                            session_id: &session,
                            message: "the session is closed",
                            ..Signal::bare("oxap-session-closed", id)
                        };
                        self.send(
                            writer,
                            limit,
                            &full,
                            &Signal::bare("oxap-session-closed", id),
                        );
                    }
                    return;
                }
            }
        }
    }
}

fn futures_next(
    subscription: &mut Subscription,
) -> impl std::future::Future<Output = Option<Result<oxap_protocol::Envelope, HubError>>> + '_ {
    std::future::poll_fn(move |context| {
        futures_core::Stream::poll_next(std::pin::Pin::new(&mut *subscription), context)
    })
}

enum FrameError {
    Defect(String),
    Io(std::io::Error),
}

fn read_frame(input: &mut impl BufRead, limit: usize) -> Result<Option<Vec<u8>>, FrameError> {
    let mut frame = Vec::new();
    loop {
        let available = input.fill_buf().map_err(FrameError::Io)?;
        if available.is_empty() {
            if frame.is_empty() {
                return Ok(None);
            }
            return Err(FrameError::Defect("unterminated final line".into()));
        }
        let (taken, ended) = match available.iter().position(|byte| *byte == b'\n') {
            Some(at) => (at + 1, true),
            None => (available.len(), false),
        };
        if frame.len() + taken > limit + 1 {
            return Err(FrameError::Defect(format!(
                "line exceeds the {limit}-byte frame limit"
            )));
        }
        frame.extend_from_slice(&available[..taken]);
        input.consume(taken);
        if !ended {
            continue;
        }
        frame.pop();
        if frame.contains(&b'\r') {
            return Err(FrameError::Defect(
                "carriage return is not valid framing".into(),
            ));
        }
        if frame.is_empty() {
            return Err(FrameError::Defect("empty line".into()));
        }
        if std::str::from_utf8(&frame).is_err() {
            return Err(FrameError::Defect("line is not UTF-8".into()));
        }
        return Ok(Some(frame));
    }
}

struct Members(Vec<(String, Box<RawValue>)>);

impl<'de> Deserialize<'de> for Members {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Collect;

        impl<'de> Visitor<'de> for Collect {
            type Value = Members;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("request is not a JSON object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Members, A::Error> {
                let mut members = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    members.push((key, map.next_value::<Box<RawValue>>()?));
                }
                Ok(Members(members))
            }
        }

        deserializer.deserialize_map(Collect)
    }
}

fn invalid(detail: impl fmt::Display) -> String {
    trim(&format!("invalid JSON request: {detail}"))
}

fn decode_request(frame: &[u8]) -> Result<Request, String> {
    let mut deserializer = serde_json::Deserializer::from_slice(frame);
    let Members(members) = Members::deserialize(&mut deserializer).map_err(invalid)?;
    deserializer
        .end()
        .map_err(|_| invalid("trailing data after the request object"))?;
    let mut request = Request::default();
    let mut id = None;
    for (key, value) in members {
        if request.present.contains(&key) {
            return Err(invalid(format!("repeated key {key:?}")));
        }
        let typed = |ok: bool| {
            if ok {
                Ok(())
            } else {
                Err(invalid(format!("field {key:?} has the wrong type")))
            }
        };
        let raw = matches!(key.as_str(), "after" | "request");
        let parsed: Value = if raw {
            Value::Null
        } else {
            serde_json::from_str(value.get()).map_err(invalid)?
        };
        match key.as_str() {
            "id" => {
                id = parsed.as_i64();
                typed(id.is_some())?;
            }
            "op" => {
                typed(parsed.is_string())?;
                request.op = parsed.as_str().unwrap_or_default().to_owned();
            }
            "adapter" | "session_id" | "run_id" | "cursor" => {
                typed(parsed.is_string() || parsed.is_null())?;
                let text = parsed.as_str().unwrap_or_default().to_owned();
                match key.as_str() {
                    "session_id" => request.session_id = text,
                    "run_id" => request.run_id = text,
                    "adapter" => request.adapter = text,
                    _ => request.cursor = text,
                }
            }
            "limit" => {
                typed(parsed.is_i64() || parsed.is_null())?;
                request.limit = parsed.as_i64();
            }
            "subscription" => {
                typed(parsed.is_i64() || parsed.is_null())?;
                request.subscription = parsed.as_i64();
            }
            "allow_degraded_features" => {
                typed(match &parsed {
                    Value::Array(items) => items.iter().all(Value::is_string),
                    Value::Null => true,
                    _ => false,
                })?;
                request.allow_degraded_features = parsed
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect();
            }
            "request" => request.request = Some(value),
            "after" => request.after = Some(value),
            _ => {
                return Err(invalid(format!(
                    "field {key:?} must use its exact protocol spelling"
                )))
            }
        }
        request.present.push(key);
    }
    request.id = id.ok_or_else(|| invalid("id is required"))?;
    if request.op.is_empty() {
        return Err(invalid("op is required"));
    }
    Ok(request)
}

fn trim(message: &str) -> String {
    match message.char_indices().nth(MESSAGE_LIMIT) {
        Some((at, _)) => format!("{}…", &message[..at]),
        None => message.to_owned(),
    }
}

type Answer = Result<Value, WireError>;

impl Request {
    fn only(&self, allowed: &[&str]) -> Result<(), WireError> {
        let extra: Vec<&str> = PARAMS
            .into_iter()
            .filter(|param| !allowed.contains(param) && self.present.iter().any(|key| key == param))
            .collect();
        if extra.is_empty() {
            return Ok(());
        }
        Err(WireError {
            code: "invalid_request",
            message: format!(
                "op {:?} accepts no {} parameter",
                trim(&self.op),
                extra.join(", ")
            ),
            details: None,
        })
    }
}

fn next_id(ids: &Ids, kind: &str) -> String {
    let next = ids.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    format!("oxap-{kind}-{next}")
}

fn session(hub: &Hub, id: &str) -> Result<std::sync::Arc<crate::HubSession>, WireError> {
    hub.session(&id.into()).map_err(|err| WireError {
        code: "unknown_session",
        message: trim(&err.to_string()),
        details: None,
    })
}

pub(crate) fn wire(code: &'static str, message: impl fmt::Display) -> WireError {
    WireError {
        code,
        message: trim(&message.to_string()),
        details: None,
    }
}

const MAX_ENVELOPE_BYTES: usize = 16 << 20;

pub(crate) fn retired(value: &Value) -> bool {
    value["protocol"] == RETIRED_PROTOCOL && value["version"] == RETIRED_VERSION
}

fn gate_request(
    raw: Option<&RawValue>,
    want: &[oxap_protocol::EnvelopeType],
) -> Result<oxap_protocol::Envelope, WireError> {
    let raw = raw
        .map(RawValue::get)
        .filter(|text| *text != "null")
        .ok_or_else(|| wire("invalid_request", "the op requires a \"request\" envelope"))?;
    if raw.len() > MAX_ENVELOPE_BYTES {
        return Err(wire(
            "request_too_large",
            "request envelope exceeds the daemon limit",
        ));
    }
    let value: Value = serde_json::from_str(raw).map_err(|err| wire("malformed_json", err))?;
    if !value.is_object() {
        return Err(wire(
            "malformed_json",
            "the request envelope is not an object",
        ));
    }
    if retired(&value) {
        return Err(wire(
            "unsupported_version",
            format!("{RETIRED_PROTOCOL} {RETIRED_VERSION} is retired; this endpoint speaks {PROTOCOL} {VERSION}"),
        ));
    }
    let validator = crate::schema::envelope_validator().map_err(|err| wire("internal", err))?;
    validator
        .validate(&value)
        .map_err(|err| wire("schema_invalid", err))?;
    let envelope = oxap_protocol::Envelope::parse(raw.as_bytes())
        .map_err(|err| wire("malformed_json", err))?;
    if !want.contains(&envelope.envelope_type) {
        let names: Vec<&str> = want.iter().map(|kind| kind.as_str()).collect();
        return Err(wire(
            "type_mismatch",
            format!(
                "op expects {}, got {}",
                names.join(" or "),
                envelope.envelope_type.as_str()
            ),
        ));
    }
    Ok(envelope)
}

fn payload<T: serde::de::DeserializeOwned>(
    envelope: &oxap_protocol::Envelope,
) -> Result<T, WireError> {
    envelope
        .decode_payload()
        .map_err(|err| wire("invalid_payload", err))
}

fn reply(
    kind: oxap_protocol::EnvelopeType,
    request: &oxap_protocol::Envelope,
    session_id: oxap_protocol::SessionId,
    run_id: oxap_protocol::RunId,
    body: &impl Serialize,
    ids: &Ids,
) -> Answer {
    let mut response = oxap_protocol::Envelope::new(kind, next_id(ids, "response"), body)
        .map_err(|err| wire("internal", err))?;
    response.in_reply_to = Some(request.id.clone());
    response.session_id = Some(session_id);
    response.run_id = Some(run_id);
    response.capability_revision = request.capability_revision.clone();
    serde_json::to_value(&response).map_err(|err| wire("internal", err))
}

fn adapter_code(err: &crate::HubError) -> &'static str {
    use oxap_adapter::Error;
    match err {
        crate::HubError::ScopeMismatch { .. } => "scope_mismatch",
        crate::HubError::Adapter(Error::SessionClosed) => "session_closed",
        crate::HubError::Adapter(Error::RunNotFound) => "run_not_found",
        crate::HubError::Adapter(Error::RunAlreadyTerminal { .. }) => "run_terminal",
        crate::HubError::Adapter(
            Error::InteractionNotFound
            | Error::InteractionResolved
            | Error::WrongResponder
            | Error::InvalidResolution,
        ) => "resolution_rejected",
        _ => "internal",
    }
}

fn transcript(hub: &Hub, request: &Request) -> Answer {
    use oxap_protocol::{TRANSCRIPT_LOAD_DEFAULT_LIMIT, TRANSCRIPT_LOAD_MAX_LIMIT};
    let limit = match request.limit {
        None => TRANSCRIPT_LOAD_DEFAULT_LIMIT,
        Some(limit) if (1..=TRANSCRIPT_LOAD_MAX_LIMIT).contains(&limit) => limit,
        Some(_) => {
            return Err(wire(
                "invalid_request",
                format!("transcript: limit must be from 1 to {TRANSCRIPT_LOAD_MAX_LIMIT}"),
            ))
        }
    };
    let id = oxap_protocol::SessionId::from(request.session_id.as_str());
    let native = match hub.held_native(&id) {
        Some(native) => native,
        None => hub
            .recorded_native(&id)
            .map_err(|_| wire("history_failed", "the session history could not be read"))?
            .ok_or_else(|| {
                wire(
                    "unknown_session",
                    format!("no session {:?}", request.session_id),
                )
            })?,
    };
    let page =
        block_on(hub.transcript_page(&native, &request.cursor, limit as usize)).map_err(|err| {
            match err {
                HubError::Adapter(oxap_adapter::Error::InvalidCursor) => {
                    wire("invalid_cursor", err)
                }
                _ => wire("internal", err),
            }
        })?;
    let Some(mut page) = page else {
        return Err(detailed(
            "unsupported_feature",
            "transcript: this session's adapter keeps no transcript it can read",
            serde_json::json!({
                "feature": oxap_protocol::FEATURE_TRANSCRIPT_LOAD,
                "reason": oxap_adapter::CONTROL_UNADVERTISED,
            }),
        ));
    };
    page.session_id = id;
    serde_json::to_value(&page).map_err(|err| wire("internal", err))
}

fn submit_refusal(err: HubError) -> WireError {
    refusal(&err).unwrap_or_else(|| {
        wire(
            match &err {
                HubError::ScopeMismatch { .. } => "scope_mismatch",
                HubError::SessionClosed(_)
                | HubError::Adapter(oxap_adapter::Error::SessionClosed) => "session_closed",
                HubError::Adapter(oxap_adapter::Error::RunActive) => "run_active",
                HubError::Adapter(
                    oxap_adapter::Error::InvalidSubmission | oxap_adapter::Error::UnsupportedInput,
                ) => "invalid_submission",
                _ => "internal",
            },
            err,
        )
    })
}

pub(crate) fn settings_request(
    envelope: &oxap_protocol::Envelope,
) -> Result<oxap_protocol::SessionSettingsUpdateRequest, WireError> {
    let mut asked: oxap_protocol::SessionSettingsUpdateRequest = payload(envelope)?;
    for (key, raw) in &envelope.extensions {
        let value = serde_json::from_str(raw.get()).map_err(|err| wire("invalid_payload", err))?;
        asked.extensions.insert(key.clone(), value);
    }
    Ok(asked)
}

fn settings(hub: &Hub, request: &Request, ids: &Ids) -> Answer {
    let envelope = gate_request(
        request.request.as_deref(),
        &[oxap_protocol::EnvelopeType::SESSION_SETTINGS_UPDATE_REQUEST],
    )?;
    let asked = settings_request(&envelope)?;
    let entry = session(hub, &request.session_id)?;
    let (updated, _) = block_on(entry.update_settings(asked)).map_err(submit_refusal)?;
    let mut response = oxap_protocol::Envelope::new(
        oxap_protocol::EnvelopeType::SESSION_SETTINGS_UPDATE_RESPONSE,
        next_id(ids, "response"),
        &updated,
    )
    .map_err(|err| wire("internal", err))?;
    response.in_reply_to = Some(envelope.id.clone());
    response.session_id = Some(updated.session_id.clone());
    response.capability_revision = envelope.capability_revision.clone();
    serde_json::to_value(&response).map_err(|err| wire("internal", err))
}

fn model_switch(hub: &Hub, request: &Request, ids: &Ids) -> Answer {
    use oxap_protocol::EnvelopeType;
    let envelope = gate_request(
        request.request.as_deref(),
        &[EnvelopeType::SESSION_MODEL_SWITCH_REQUEST],
    )?;
    let asked: oxap_protocol::SessionModelSwitchRequest = payload(&envelope)?;
    let id = request.session_id.as_str().into();
    if asked.session_id != id || envelope.session_id.as_ref() != Some(&id) {
        return Err(wire(
            "scope_mismatch",
            "session_id does not match the addressed session",
        ));
    }
    let entry = session(hub, &request.session_id)?;
    let (switched, state) = block_on(entry.switch_model(asked)).map_err(submit_refusal)?;
    entry.record_model(&state);
    session_reply(
        EnvelopeType::SESSION_MODEL_SWITCH_RESPONSE,
        &envelope,
        entry.id(),
        &switched,
        ids,
    )
}

fn catalog_refusal(err: HubError, otherwise: &'static str) -> WireError {
    if let Some(refused) = refusal(&err) {
        return refused;
    }
    match err {
        HubError::Adapter(oxap_adapter::Error::ToolCatalogUnavailable) => detailed(
            "unsupported_feature",
            &err,
            serde_json::json!({
                "feature": oxap_protocol::FEATURE_TOOLS_LIST,
                "reason": oxap_adapter::CONTROL_UNADVERTISED,
            }),
        ),
        HubError::ScopeMismatch { .. } => wire("scope_mismatch", err),
        HubError::SessionClosed(_) | HubError::Adapter(oxap_adapter::Error::SessionClosed) => {
            wire("session_closed", err)
        }
        _ => wire(otherwise, err),
    }
}

fn listing(
    ids: &Ids,
    kind: oxap_protocol::EnvelopeType,
    payload: &impl Serialize,
    session_id: &oxap_protocol::SessionId,
    revision: String,
) -> Answer {
    let mut response = oxap_protocol::Envelope::new(kind, next_id(ids, "response"), payload)
        .map_err(|err| wire("internal", err))?;
    response.in_reply_to = Some(next_id(ids, "request").into());
    response.session_id = Some(session_id.clone());
    response.capability_revision = Some(revision);
    serde_json::to_value(&response).map_err(|err| wire("internal", err))
}

enum SubmitOperation {
    Message(oxap_adapter::SubmitRequest),
    Compact(oxap_adapter::CompactRequest),
}

impl SubmitOperation {
    fn decode(envelope: &oxap_protocol::Envelope) -> Result<Self, WireError> {
        if envelope.envelope_type == oxap_protocol::EnvelopeType::SESSION_COMPACT_REQUEST {
            Ok(Self::Compact(oxap_adapter::CompactRequest {
                request: payload(envelope)?,
                envelope_id: envelope.id.clone(),
            }))
        } else {
            Ok(Self::Message(oxap_adapter::SubmitRequest {
                request: payload(envelope)?,
                envelope_id: envelope.id.clone(),
            }))
        }
    }

    fn admit(self, entry: &Arc<HubSession>) -> Result<SubmitAdmission, WireError> {
        use oxap_protocol::EnvelopeType;
        match self {
            Self::Message(request) => {
                let admission =
                    block_on(entry.submit_until_published(request)).map_err(submit_refusal)?;
                Ok(SubmitAdmission {
                    kind: EnvelopeType::SESSION_MESSAGE_SUBMIT_RESPONSE,
                    payload: serde_json::to_value(&admission)
                        .map_err(|err| wire("internal", err))?,
                    session: admission.session_id,
                    run: admission.run_id,
                    mode: admission.admission,
                })
            }
            Self::Compact(request) => {
                let admission = block_on(entry.compact(request)).map_err(submit_refusal)?;
                Ok(SubmitAdmission {
                    kind: EnvelopeType::SESSION_COMPACT_RESPONSE,
                    payload: serde_json::to_value(&admission)
                        .map_err(|err| wire("internal", err))?,
                    session: admission.session_id,
                    run: admission.run_id,
                    mode: admission.admission,
                })
            }
        }
    }
}

struct SubmitAdmission {
    kind: oxap_protocol::EnvelopeType,
    payload: Value,
    session: oxap_protocol::SessionId,
    run: Option<oxap_protocol::RunId>,
    mode: oxap_protocol::Admission,
}

impl SubmitAdmission {
    fn acknowledgement(&self, request: &oxap_protocol::Envelope, ids: &Ids) -> Answer {
        let mut response = oxap_protocol::Envelope::new(
            self.kind.clone(),
            next_id(ids, "response"),
            &self.payload,
        )
        .map_err(|err| wire("internal", err))?;
        response.in_reply_to = Some(request.id.clone());
        response.session_id = Some(self.session.clone());
        response.run_id = self.run.clone();
        response.capability_revision = request.capability_revision.clone();
        serde_json::to_value(&response).map_err(|err| wire("internal", err))
    }
}

pub(crate) fn publication(hub: &Hub, request: &Request) -> Option<crate::Held> {
    if request.op != "submit" {
        return None;
    }
    let raw = request.request.as_deref()?;
    let named = serde_json::from_str::<Value>(raw.get()).ok()?;
    let id = named.get("id")?.as_str()?;
    let entry = hub.session(&request.session_id.as_str().into()).ok()?;
    Some(crate::Held::published(entry, id.into()))
}

fn submit(hub: &Hub, request: &Request, ids: &Ids, limit: usize) -> Answer {
    use oxap_protocol::EnvelopeType;
    let envelope = gate_request(
        request.request.as_deref(),
        &[
            EnvelopeType::SESSION_MESSAGE_SUBMIT_REQUEST,
            EnvelopeType::SESSION_COMPACT_REQUEST,
        ],
    )?;
    let operation = SubmitOperation::decode(&envelope)?;
    let entry = session(hub, &request.session_id)?;
    let admission = operation.admit(&entry)?;
    let answer = admission.acknowledgement(&envelope, ids)?;
    if response_line(request.id, Ok(answer.clone())).is_ok_and(|line| line.len() <= limit) {
        return Ok(answer);
    }
    let rollback = match admission.run {
        Some(_) if admission.mode == oxap_protocol::Admission::STEERED => Ok(Rollback::Steered),
        Some(run) => rollback_run(hub, &entry, &run),
        None => Ok(Rollback::AlreadySettled),
    };
    Err(rollback_refusal(rollback))
}

enum Rollback {
    Steered,
    AlreadySettled,
    Observed(oxap_protocol::EnvelopeType),
    Unconfirmed,
}

fn rollback_refusal(rollback: Result<Rollback, HubError>) -> WireError {
    let outcome = match rollback {
        Ok(Rollback::Steered) => "the steered run was left running".to_owned(),
        Ok(Rollback::Observed(kind)) if kind == oxap_protocol::EnvelopeType::RUN_CANCELLED => {
            "the run was cancelled".to_owned()
        }
        Ok(Rollback::Observed(kind)) => format!("the run settled before the rollback ({kind})"),
        Ok(Rollback::Unconfirmed) => {
            "the run's cancellation did not settle within the rollback window and may still be live"
                .to_owned()
        }
        Ok(Rollback::AlreadySettled)
        | Err(
            HubError::Adapter(
                oxap_adapter::Error::RunAlreadyTerminal { .. }
                | oxap_adapter::Error::RunNotFound
                | oxap_adapter::Error::SessionClosed,
            )
            | HubError::SessionClosed(_),
        ) => "the run settled before the rollback".to_owned(),
        Err(_) => "rolling the run back failed and the run may still be live".to_owned(),
    };
    wire(
        "response_too_large",
        format!("the submit acknowledgement exceeds the frame limit; {outcome}"),
    )
}

fn rollback_run(
    hub: &Hub,
    entry: &HubSession,
    run: &oxap_protocol::RunId,
) -> Result<Rollback, HubError> {
    let mut subscription = hub.subscribe(entry.id())?;
    let canceller = subscription.canceller();
    let (done, waiting) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if waiting.recv_timeout(SHUTDOWN_WINDOW) == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            canceller.cancel();
        }
    });
    block_on(entry.cancel(run.clone()))?;
    let outcome = await_rollback(&mut subscription, run);
    drop(done);
    Ok(outcome)
}

fn await_rollback(subscription: &mut Subscription, run: &oxap_protocol::RunId) -> Rollback {
    use oxap_protocol::EnvelopeType;
    while let Some(Ok(envelope)) = block_on(futures_next(subscription)) {
        if envelope.run_id.as_ref() == Some(run)
            && [
                EnvelopeType::RUN_CANCELLED,
                EnvelopeType::RUN_COMPLETED,
                EnvelopeType::RUN_FAILED,
            ]
            .contains(&envelope.envelope_type)
        {
            return Rollback::Observed(envelope.envelope_type);
        }
    }
    Rollback::Unconfirmed
}

const TASK_CANCEL_REQUEST: oxap_protocol::EnvelopeType =
    oxap_protocol::EnvelopeType::from_static("session.task.cancel.request");
const TASK_CANCEL_RESPONSE: oxap_protocol::EnvelopeType =
    oxap_protocol::EnvelopeType::from_static("session.task.cancel.response");

fn cancel(hub: &Hub, request: &Request, ids: &Ids) -> Answer {
    let envelope = gate_request(
        request.request.as_deref(),
        &[
            oxap_protocol::EnvelopeType::RUN_CANCEL_REQUEST,
            TASK_CANCEL_REQUEST,
        ],
    )?;
    if envelope.envelope_type == TASK_CANCEL_REQUEST {
        return cancel_task(hub, request, &envelope, ids);
    }
    let asked: oxap_protocol::RunCancelRequest = payload(&envelope)?;
    let entry = session(hub, &request.session_id)?;
    if &asked.session_id != entry.id() {
        return Err(wire(
            "scope_mismatch",
            format!(
                "payload session_id \"{}\" does not match the addressed session \"{}\"",
                asked.session_id,
                entry.id()
            ),
        ));
    }
    let ack = block_on(entry.cancel(asked.run_id)).map_err(|err| wire(adapter_code(&err), err))?;
    reply(
        oxap_protocol::EnvelopeType::RUN_CANCEL_RESPONSE,
        &envelope,
        ack.session_id.clone(),
        ack.run_id.clone(),
        &ack,
        ids,
    )
}

fn cancel_task(
    hub: &Hub,
    request: &Request,
    envelope: &oxap_protocol::Envelope,
    ids: &Ids,
) -> Answer {
    let asked: oxap_protocol::SessionTaskCancelRequest = payload(envelope)?;
    let entry = session(hub, &request.session_id)?;
    if !addresses(envelope, &asked.session_id, entry.id()) {
        return Err(wire(
            "scope_mismatch",
            "request session does not match the addressed session",
        ));
    }
    let ack = block_on(entry.cancel_task(asked.task_id)).map_err(|err| {
        use oxap_adapter::Error;
        wire(
            match &err {
                crate::HubError::Adapter(
                    Error::UnsupportedInput
                    | Error::UnsupportedControl(_)
                    | Error::DegradedControl(_),
                ) => "unsupported_feature",
                crate::HubError::Adapter(Error::InvalidSubmission) => "invalid_submission",
                crate::HubError::Adapter(Error::SessionClosed) => "session_closed",
                _ => "internal",
            },
            err,
        )
    })?;
    session_reply(TASK_CANCEL_RESPONSE, envelope, entry.id(), &ack, ids)
}

fn addresses(
    envelope: &oxap_protocol::Envelope,
    payload: &oxap_protocol::SessionId,
    addressed: &oxap_protocol::SessionId,
) -> bool {
    payload == addressed
        && envelope
            .session_id
            .as_ref()
            .is_none_or(|id| id.as_str().is_empty() || id == addressed)
}

fn session_reply(
    kind: oxap_protocol::EnvelopeType,
    request: &oxap_protocol::Envelope,
    session: &oxap_protocol::SessionId,
    body: &impl Serialize,
    ids: &Ids,
) -> Answer {
    let mut response = oxap_protocol::Envelope::new(kind, next_id(ids, "response"), body)
        .map_err(|err| wire("internal", err))?;
    response.in_reply_to = Some(request.id.clone());
    response.session_id = Some(session.clone());
    response.capability_revision = request.capability_revision.clone();
    serde_json::to_value(&response).map_err(|err| wire("internal", err))
}

const TASK_OUTPUT_REQUEST: oxap_protocol::EnvelopeType =
    oxap_protocol::EnvelopeType::from_static("session.task.output.request");
const TASK_OUTPUT_RESPONSE: oxap_protocol::EnvelopeType =
    oxap_protocol::EnvelopeType::from_static("session.task.output.response");

fn task_output(hub: &Hub, request: &Request, ids: &Ids) -> Answer {
    let envelope = gate_request(request.request.as_deref(), &[TASK_OUTPUT_REQUEST])?;
    let asked: oxap_protocol::SessionTaskOutputRequest = payload(&envelope)?;
    let entry = session(hub, &request.session_id)?;
    if !addresses(&envelope, &asked.session_id, entry.id()) {
        return Err(wire(
            "scope_mismatch",
            "request session does not match the addressed session",
        ));
    }
    let output = block_on(entry.task_output(asked.task_id, asked.from)).map_err(|err| {
        use oxap_adapter::Error;
        wire(
            match &err {
                crate::HubError::Adapter(Error::InvalidRequest) => "invalid_request",
                crate::HubError::Adapter(Error::InvalidSubmission) => "invalid_submission",
                crate::HubError::Adapter(
                    Error::UnsupportedInput
                    | Error::UnsupportedControl(_)
                    | Error::DegradedControl(_),
                ) => "unsupported_feature",
                crate::HubError::Adapter(Error::SessionClosed) => "session_closed",
                _ => "internal",
            },
            err,
        )
    })?;
    session_reply(TASK_OUTPUT_RESPONSE, &envelope, entry.id(), &output, ids)
}

fn resolve_call(entry: &HubSession, envelope: &oxap_protocol::Envelope, ids: &Ids) -> Answer {
    let asked: oxap_protocol::ActionCallResolveRequest = payload(envelope)?;
    let run = asked.run_id.clone();
    let answer = block_on(entry.resolve_call(oxap_adapter::CallResolution {
        request_id: envelope.id.clone(),
        request: asked,
    }))
    .map_err(|err| {
        refusal(&err).unwrap_or_else(|| {
            wire(
                match &err {
                    HubError::ScopeMismatch { .. } => "scope_mismatch",
                    HubError::Adapter(oxap_adapter::Error::UnsupportedInput) => {
                        "unsupported_feature"
                    }
                    HubError::SessionClosed(_)
                    | HubError::Adapter(oxap_adapter::Error::SessionClosed) => "session_closed",
                    _ => "internal",
                },
                err,
            )
        })
    })?;
    let mut response = oxap_protocol::Envelope::new(
        oxap_protocol::EnvelopeType::ACTION_CALL_RESOLVE_RESPONSE,
        next_id(ids, "response"),
        &answer,
    )
    .map_err(|err| wire("internal", err))?;
    response.in_reply_to = Some(envelope.id.clone());
    response.session_id = Some(entry.id().clone());
    response.run_id = Some(run);
    response.capability_revision = envelope.capability_revision.clone();
    serde_json::to_value(&response).map_err(|err| wire("internal", err))
}

fn resolve(hub: &Hub, request: &Request, ids: &Ids) -> Answer {
    use oxap_protocol::EnvelopeType;
    let envelope = gate_request(
        request.request.as_deref(),
        &[
            EnvelopeType::ACTION_PERMISSION_RESOLVE_REQUEST,
            EnvelopeType::USER_INPUT_RESOLVE_REQUEST,
            EnvelopeType::ACTION_CALL_RESOLVE_REQUEST,
        ],
    )?;
    let entry = session(hub, &request.session_id)?;
    let mut resolution = oxap_adapter::InteractionResolution::default();
    let (kind, interaction, session_id, _) =
        if envelope.envelope_type == EnvelopeType::ACTION_PERMISSION_RESOLVE_REQUEST {
            let asked: oxap_protocol::PermissionResolveRequest = payload(&envelope)?;
            let named = (
                EnvelopeType::ACTION_PERMISSION_RESOLVE_RESPONSE,
                asked.interaction_id.clone(),
                asked.session_id.clone(),
                asked.run_id.clone(),
            );
            resolution.run_id = asked.run_id.clone();
            resolution.responded_by = asked.responded_by.clone();
            resolution.permission = Some(asked);
            named
        } else if envelope.envelope_type == EnvelopeType::USER_INPUT_RESOLVE_REQUEST {
            let asked: oxap_protocol::UserInputResolveRequest = payload(&envelope)?;
            let named = (
                EnvelopeType::USER_INPUT_RESOLVE_RESPONSE,
                asked.interaction_id.clone(),
                asked.session_id.clone(),
                asked.run_id.clone(),
            );
            resolution.run_id = asked.run_id.clone();
            resolution.responded_by = asked.responded_by.clone();
            resolution.input = Some(asked);
            named
        } else {
            return resolve_call(&entry, &envelope, ids);
        };
    let run = resolution.run_id.clone();
    block_on(entry.resolve(resolution)).map_err(|err| wire(adapter_code(&err), err))?;
    let body = oxap_protocol::UserInputResolveResponse {
        interaction_id: interaction,
        session_id,
        run_id: run.clone(),
        accepted: true,
    };
    reply(kind, &envelope, entry.id().clone(), run, &body, ids)
}

fn rfc3339(ms: i64) -> String {
    let seconds = ms.div_euclid(1000);
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let of_era = shifted.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

pub(crate) fn dispatch(hub: &Hub, request: &Request, ids: &Ids, limit: usize) -> Answer {
    match request.op.as_str() {
        "capabilities" => {
            request.only(&["adapter"])?;
            if request.adapter.is_empty() {
                return Err(wire("invalid_request", "adapter is required"));
            }
            let correlation = next_id(ids, "request");
            let descriptor = block_on(hub.probe(&request.adapter)).map_err(|err| match err {
                HubError::UnknownAdapter(_) => wire("unknown_adapter", err),
                _ => wire("probe_failed", err),
            })?;
            let mut response = oxap_protocol::Envelope::new(
                oxap_protocol::EnvelopeType::CAPABILITIES_RESPONSE,
                next_id(ids, "response"),
                &descriptor.capabilities,
            )
            .map_err(|err| wire("internal", err))?;
            response.in_reply_to = Some(correlation.into());
            response.capability_revision = Some(descriptor.capability_revision);
            serde_json::to_value(&response).map_err(|err| wire("internal", err))
        }
        "models" => {
            request.only(&["session_id", "allow_degraded_features"])?;
            let entry = session(hub, &request.session_id)?;
            let catalog = block_on(entry.models(oxap_protocol::ModelsRequest {
                session_id: entry.id().clone(),
                allow_degraded_features: request.allow_degraded_features.clone(),
            }))
            .map_err(|err| catalog_refusal(err, "internal"))?;
            listing(
                ids,
                oxap_protocol::EnvelopeType::MODELS_RESPONSE,
                &catalog.models,
                entry.id(),
                catalog.revision,
            )
        }
        "skills" => {
            request.only(&["session_id", "allow_degraded_features"])?;
            let entry = session(hub, &request.session_id)?;
            let catalog = block_on(entry.skills(oxap_protocol::SkillsListRequest {
                session_id: entry.id().clone(),
                allow_degraded_features: request.allow_degraded_features.clone(),
            }))
            .map_err(|err| catalog_refusal(err, "skills_failed"))?;
            listing(
                ids,
                oxap_protocol::EnvelopeType::SKILLS_LIST_RESPONSE,
                &catalog.skills,
                entry.id(),
                catalog.revision,
            )
        }
        "tools" => {
            request.only(&["session_id", "allow_degraded_features"])?;
            let entry = session(hub, &request.session_id)?;
            let catalog = block_on(entry.tools(oxap_protocol::ToolsListRequest {
                session_id: Some(entry.id().clone()),
                allow_degraded_features: request.allow_degraded_features.clone(),
            }))
            .map_err(|err| catalog_refusal(err, "tools_failed"))?;
            listing(
                ids,
                oxap_protocol::EnvelopeType::ACTION_TOOLS_LIST_RESPONSE,
                &catalog.tools,
                entry.id(),
                catalog.revision,
            )
        }
        "work.start" => {
            request.only(&["adapter", "request"])?;
            crate::workwire::start(hub, &request.adapter, request.request.as_deref())
        }
        "work.send" => {
            request.only(&["session_id", "request"])?;
            crate::workwire::send(
                hub,
                &request.session_id.as_str().into(),
                request.request.as_deref(),
            )
        }
        "work.list" => {
            request.only(&["request"])?;
            crate::workwire::parse_list(request.request.as_deref())
                .and_then(|asked| crate::workwire::list(hub, asked))
        }
        "work.capabilities" => {
            request.only(&[])?;
            crate::workwire::capabilities(hub)
        }
        "work.status" | "work.stop" | "work.read" => {
            let id = oxap_protocol::SessionId::from(request.session_id.as_str());
            let answered = match request.op.as_str() {
                "work.status" => {
                    request.only(&["session_id"])?;
                    crate::workwire::status(hub, &id)
                }
                "work.stop" => {
                    request.only(&["session_id"])?;
                    crate::workwire::stop(hub, &id)
                }
                _ => {
                    request.only(&["session_id", "after", "limit"])?;
                    let after = match request.after.as_deref().map(RawValue::get) {
                        None | Some("null") => None,
                        Some(text) => Some(
                            text.parse::<u64>()
                                .map_err(|_| wire("invalid_request", "after is a whole number"))?,
                        ),
                    };
                    crate::workwire::read(hub, &id, after, request.limit)
                }
            };
            answered
        }
        "transcript" => {
            request.only(&["session_id", "cursor", "limit"])?;
            transcript(hub, request)
        }
        "history" => {
            request.only(&["cursor", "limit"])?;
            if request
                .limit
                .is_some_and(|limit| !(1..=oxap_binding::MAX_LIMIT as i64).contains(&limit))
            {
                return Err(wire("invalid_request", oxap_binding::Error::InvalidLimit));
            }
            let page = hub
                .session_history(&request.cursor, request.limit.unwrap_or(0))
                .map_err(|err| match err {
                    HubError::NoSessionHistory => detailed(
                        "unsupported_feature",
                        &err,
                        serde_json::json!({
                            "feature": oxap_protocol::FEATURE_SESSION_LIST,
                            "reason": oxap_adapter::CONTROL_UNADVERTISED,
                        }),
                    ),
                    HubError::Binding(oxap_binding::Error::InvalidCursor) => {
                        wire("invalid_cursor", oxap_binding::Error::InvalidCursor)
                    }
                    HubError::Binding(oxap_binding::Error::InvalidLimit) => {
                        wire("invalid_request", oxap_binding::Error::InvalidLimit)
                    }
                    _ => wire("history_failed", "the session history could not be read"),
                })?;
            serde_json::to_value(&page).map_err(|err| wire("internal", err))
        }
        "submit" => {
            request.only(&["session_id", "request"])?;
            submit(hub, request, ids, limit)
        }
        "sessions" => {
            request.only(&[])?;
            let listed: Vec<Value> = block_on(hub.session_statuses())
                .into_iter()
                .map(|status| {
                    let mut info = serde_json::json!({
                        "session_id": status.session_id,
                        "adapter": status.adapter,
                        "status": status.status,
                        "created_at": rfc3339(status.created_ms),
                    });
                    if let Some(run) = status.active_run_id {
                        info["active_run_id"] = serde_json::json!(run);
                    }
                    if !status.active_runs.is_empty() {
                        info["active_runs"] = serde_json::json!(status.active_runs);
                    }
                    info
                })
                .collect();
            Ok(serde_json::json!({ "sessions": listed }))
        }
        "state" => {
            request.only(&["session_id"])?;
            let entry = session(hub, &request.session_id)?;
            let state = match block_on(entry.state()) {
                Ok(state) => state,
                Err(crate::HubError::Adapter(oxap_adapter::Error::SessionClosed)) => {
                    oxap_protocol::SessionState {
                        session_id: entry.id().clone(),
                        status: oxap_protocol::SessionStatus::CLOSED,
                        ..oxap_protocol::SessionState::default()
                    }
                }
                Err(err) => {
                    return Err(WireError {
                        code: "state_failed",
                        message: trim(&err.to_string()),
                        details: None,
                    })
                }
            };
            let mut envelope = oxap_protocol::Envelope::new(
                oxap_protocol::EnvelopeType::SESSION_STATE_RESPONSE,
                next_id(ids, "response"),
                &state,
            )
            .map_err(|err| WireError {
                code: "internal",
                message: trim(&err.to_string()),
                details: None,
            })?;
            envelope.in_reply_to = Some(next_id(ids, "request").into());
            envelope.session_id = Some(state.session_id.clone());
            Ok(serde_json::to_value(&envelope).unwrap_or(Value::Null))
        }
        "settings" => {
            request.only(&["session_id", "request"])?;
            settings(hub, request, ids)
        }
        oxap_protocol::FEATURE_SESSION_MODEL_SWITCH => {
            request.only(&["session_id", "request"])?;
            model_switch(hub, request, ids)
        }
        "cancel" => {
            request.only(&["session_id", "request"])?;
            cancel(hub, request, ids)
        }
        "task_output" => {
            request.only(&["session_id", "request"])?;
            task_output(hub, request, ids)
        }
        "resolve" => {
            request.only(&["session_id", "request"])?;
            resolve(hub, request, ids)
        }
        "close" => {
            request.only(&["session_id"])?;
            let entry = session(hub, &request.session_id)?;
            block_on(entry.close()).map_err(|err| WireError {
                code: match &err {
                    crate::HubError::Adapter(oxap_adapter::Error::RunActive) => "run_active",
                    crate::HubError::Adapter(oxap_adapter::Error::SessionClosed) => {
                        "session_closed"
                    }
                    _ => "internal",
                },
                message: trim(&err.to_string()),
                details: None,
            })?;
            Ok(Value::Null)
        }
        "adapters" => {
            request.only(&[])?;
            Ok(adapters(hub))
        }
        _ => Err(WireError {
            code: "unknown_op",
            message: format!("no op {:?}", trim(&request.op)),
            details: None,
        }),
    }
}

#[derive(Serialize)]
struct AdapterInfo {
    name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    capability_revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    capabilities: Option<oxap_protocol::CapabilityDescriptor>,
    #[serde(skip_serializing_if = "String::is_empty")]
    error: String,
}

fn adapters(hub: &Hub) -> Value {
    let listed: Vec<AdapterInfo> = block_on(hub.adapters())
        .into_iter()
        .map(|(name, probed)| match probed {
            Ok(descriptor) => AdapterInfo {
                name,
                capability_revision: descriptor.capability_revision,
                capabilities: Some(descriptor.capabilities),
                error: String::new(),
            },
            Err(err) => AdapterInfo {
                name,
                capability_revision: String::new(),
                capabilities: None,
                error: trim(&err.to_string()),
            },
        })
        .collect();
    serde_json::json!({ "adapters": listed })
}

fn fitted(id: i64, answer: Answer, limit: usize) -> Result<Option<Vec<u8>>, StdioError> {
    let reduced = match &answer {
        Err(error) => Some(WireError {
            code: error.code,
            message: trim(&error.message),
            details: None,
        }),
        Ok(_) => None,
    };
    let fallback = WireError {
        code: "response_too_large",
        message: "the encoded response exceeds the frame limit".into(),
        details: None,
    };
    for candidate in [Some(answer), reduced.map(Err), Some(Err(fallback))]
        .into_iter()
        .flatten()
    {
        let line = response_line(id, candidate)?;
        if line.len() <= limit {
            return Ok(Some(line));
        }
    }
    Ok(None)
}

fn response_line(id: i64, answer: Answer) -> Result<Vec<u8>, StdioError> {
    let (result, error) = match answer {
        Ok(value) => (value, None),
        Err(error) => (Value::Null, Some(error)),
    };
    let result = serde_json::value::to_raw_value(&result).map_err(|_| StdioError::LineTooLarge)?;
    serde_json::to_vec(&Response {
        id,
        ok: error.is_none(),
        result: &result,
        error,
    })
    .map_err(|_| StdioError::LineTooLarge)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    pub(super) static CONTENDED: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>> =
        std::sync::Mutex::new(None);

    static PARKED: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn a_third_signal_ends_serving_while_a_shutdown_request_waits_on_a_parked_shutdown() {
        third_signal_while_parked(b"{\"id\":1,\"op\":\"shutdown\"}\n", "the shutdown request");
    }

    #[test]
    fn a_third_signal_ends_serving_while_eof_waits_on_a_parked_shutdown() {
        third_signal_while_parked(b"", "end of input");
    }

    fn third_signal_while_parked(input: &'static [u8], waiting: &str) {
        let _serial = super::lock(&PARKED);
        let hub = crate::Hub::new(crate::Registry::default_registry());
        let signals = super::Signals::new(&hub);
        let (contended, contention) = std::sync::mpsc::channel();
        *super::lock(&CONTENDED) = Some(contended);
        let parked = signals.stopping.write().unwrap();
        let (done, served) = std::sync::mpsc::channel();
        let serving = signals.clone();
        std::thread::spawn(move || {
            let _ = done.send(super::serve_signalled(
                &serving,
                std::io::Cursor::new(input),
                std::io::sink(),
                &super::StdioOptions::default(),
            ));
        });
        let waited = contention.recv_timeout(Duration::from_secs(10));
        assert!(signals.signal(3).is_none());
        let ended = served.recv_timeout(Duration::from_secs(10));
        drop(parked);
        *super::lock(&CONTENDED) = None;
        waited.unwrap_or_else(|_| panic!("{waiting} never waited on the parked shutdown"));
        assert!(
            ended.is_ok(),
            "the third signal did not end serving while {waiting} waited"
        );
        assert!(ended.unwrap().is_ok(), "third signal must return Ok");
    }

    #[test]
    fn the_byte_budget_admits_one_oversize_request_and_refuses_what_overfills_it() {
        let inflight = super::Inflight::new(16);
        assert!(inflight.offer(super::ADMISSION_BYTES + 1).is_ok());
        assert_eq!(
            inflight.offer(1),
            Err(format!(
                "the requests already in flight fill the frontend's {}-byte budget",
                super::ADMISSION_BYTES
            ))
        );
        inflight.release(super::ADMISSION_BYTES + 1);
        assert!(inflight.offer(super::ADMISSION_BYTES).is_ok());
        assert!(inflight.offer(1).is_err());
    }

    #[test]
    fn rfc3339_spells_utc_seconds_across_leap_days_and_centuries() {
        for (ms, want) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_400_000, "2000-02-29T00:00:00Z"),
            (1_761_782_400_123, "2025-10-30T00:00:00Z"),
            (4_102_444_799_000, "2099-12-31T23:59:59Z"),
        ] {
            assert_eq!(super::rfc3339(ms), want);
        }
    }
}
