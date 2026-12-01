use crate::{
    retryable, turn_outcome, Compaction, Compactor, Event, Outcome, RunResult, Termination,
    COMPACTED_REQUEST,
};
use crossbeam_channel::{bounded, select, Receiver, Sender};
use oxap_provider::{
    AssistantBlock, AssistantContent, AssistantMessage, ContentPart, Event as StreamEvent, Message,
    Model, StopReason, StreamOptions, TextPart, ToolCall, ToolResult, UserContent,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const EVENT_BUFFER: usize = 64;
const CLOSED_WITHOUT_TERMINAL: &str = "the provider stream closed without a terminal event";
const MAX_TURN_RETRIES: u32 = 2;
const DEFAULT_RETRY_DELAY: Duration = Duration::from_secs(1);
const DEFAULT_FIRST_BYTE_TIMEOUT: Duration = Duration::from_secs(180);
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(600);
const FIRST_BYTE_FAILURE: &str = "the provider timed out before the first byte";
const IDLE_FAILURE: &str = "the provider stream timed out";
const PROVIDER_CANCELLED: &str = "request cancelled";

struct Attempt {
    assistant: AssistantContent,
    closed_without: Option<&'static str>,
    refusal: Option<String>,
    shown: bool,
}

#[derive(Clone)]
pub struct Cancel {
    sender: Arc<Mutex<Option<Sender<()>>>>,
    done: Receiver<()>,
}

impl Cancel {
    pub fn new() -> Self {
        let (sender, done) = bounded(0);
        Cancel {
            sender: Arc::new(Mutex::new(Some(sender))),
            done,
        }
    }

    pub fn cancel(&self) {
        self.sender.lock().unwrap().take();
    }

    pub fn is_cancelled(&self) -> bool {
        self.sender.lock().unwrap().is_none()
    }

    pub fn done(&self) -> Receiver<()> {
        self.done.clone()
    }

    fn child(&self) -> Cancel {
        let child = Cancel::new();
        if self.is_cancelled() {
            child.cancel();
            return child;
        }
        let (parent, own, link) = (self.clone(), child.done(), child.clone());
        thread::spawn(move || {
            select! {
                recv(parent.done()) -> _ => link.cancel(),
                recv(own) -> _ => {}
            }
        });
        child
    }
}

impl Default for Cancel {
    fn default() -> Self {
        Cancel::new()
    }
}

pub struct TurnRequest {
    pub model: Model,
    pub messages: Vec<Message>,
    pub options: StreamOptions,
}

pub trait Streamer: Send + Sync {
    fn stream(&self, request: TurnRequest, done: Receiver<()>) -> Receiver<StreamEvent>;
}

#[derive(Clone)]
pub struct Config {
    pub model: Model,
    pub streamer: Arc<dyn Streamer>,
    pub options: StreamOptions,
    pub max_iterations: usize,
    pub retry_delay: Duration,
    pub first_byte_timeout: Duration,
    pub idle_timeout: Duration,
    pub compactor: Option<Arc<dyn Compactor>>,
}

#[derive(Default)]
struct State {
    result: Option<RunResult>,
    err: Option<String>,
    pending: HashMap<String, (ToolCall, Sender<ToolResult>)>,
}

struct Looper {
    config: Config,
    cancel: Cancel,
    events: Sender<Event>,
    state: Arc<Mutex<State>>,
    _finished: Sender<()>,
}

pub struct Run {
    cancel: Cancel,
    state: Arc<Mutex<State>>,
    events: Receiver<Event>,
    finished: Receiver<()>,
}

impl Run {
    pub fn start(parent: Cancel, config: Config, prompts: Vec<Message>) -> Run {
        let cancel = parent.child();
        let (sender, events) = bounded(EVENT_BUFFER);
        let (finished_sender, finished) = bounded(0);
        let state = Arc::new(Mutex::new(State::default()));
        let looper = Looper {
            config,
            cancel: cancel.clone(),
            events: sender,
            state: Arc::clone(&state),
            _finished: finished_sender,
        };
        thread::spawn(move || {
            looper.run_loop(prompts);
            looper.cancel.cancel();
        });
        Run {
            cancel,
            state,
            events,
            finished,
        }
    }

    pub fn events(&self) -> &Receiver<Event> {
        &self.events
    }

    pub fn wait(&self) -> Option<RunResult> {
        let _ = self.finished.recv();
        self.result()
    }

    pub fn result(&self) -> Option<RunResult> {
        self.state.lock().unwrap().result.clone()
    }

    pub fn err(&self) -> Option<String> {
        self.state.lock().unwrap().err.clone()
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn resolve_tool(&self, tool_call_id: &str, mut result: ToolResult) -> Result<(), String> {
        let found = self.state.lock().unwrap().pending.remove(tool_call_id);
        let Some((call, waiter)) = found else {
            return Err(format!(
                "agent: no tool call {tool_call_id:?} is waiting for a result"
            ));
        };
        result.tool_call_id = call.id;
        result.tool_name = call.name;
        let _ = waiter.send(result);
        Ok(())
    }
}

impl Looper {
    fn emit(&self, event: Event) {
        if !event.is_terminal() {
            while self.events.len() >= EVENT_BUFFER - 1 {
                select! {
                    recv(self.cancel.done) -> _ => return,
                    default(Duration::from_millis(1)) => {}
                }
            }
        }
        let _ = self.events.send(event);
    }

    fn settle(&self, result: RunResult) {
        self.state.lock().unwrap().result = Some(result.clone());
        self.emit(Event::AgentEnd(result));
    }

    fn fail(&self, reason: &str) {
        self.state.lock().unwrap().err = Some(format!("agent: {reason}"));
        self.emit(Event::RunFailed(reason.to_string()));
    }

    fn run_loop(&self, prompts: Vec<Message>) {
        let mut history = Vec::new();
        for prompt in prompts {
            self.emit(Event::MessageStart(prompt.clone()));
            history.push(prompt.clone());
            self.emit(Event::MessageEnd(prompt));
        }
        if history.is_empty() {
            return self.fail("a run needs at least one message to answer");
        }
        self.emit(Event::AgentStart);
        let mut turns = 0;
        let mut cut_off_tool_turns = 0;
        let mut ended = false;
        while self.config.max_iterations == 0 || turns < self.config.max_iterations {
            if self.cancel.is_cancelled() {
                ended = true;
                break;
            }
            if turns > 0 {
                self.compact_between_turns(&mut history);
                if self.cancel.is_cancelled() {
                    break;
                }
            }
            self.emit(Event::TurnStart);
            let (assistant, closed_without) = self.stream_turn(&history);
            turns += 1;
            history.push(Message::Assistant(assistant.clone()));
            if let Some(reason) = closed_without {
                self.emit(Event::TurnEnd(assistant));
                if !self.cancel.is_cancelled() {
                    return self.fail(reason);
                }
                break;
            }
            let outcome = turn_outcome(&assistant, cut_off_tool_turns);
            if outcome == Outcome::CalledTools && assistant.stop_reason == StopReason::Length {
                cut_off_tool_turns += 1;
            } else {
                cut_off_tool_turns = 0;
            }
            if outcome != Outcome::CalledTools {
                self.emit(Event::TurnEnd(assistant));
                ended = true;
                break;
            }
            let (results, live) = self.run_tool_calls(&assistant);
            self.emit(Event::TurnEnd(assistant));
            for result in results {
                let message = Message::ToolResult(result);
                self.emit(Event::MessageStart(message.clone()));
                history.push(message.clone());
                self.emit(Event::MessageEnd(message));
            }
            if !live {
                break;
            }
        }
        let termination = if self.cancel.is_cancelled() {
            Termination::Cancelled
        } else if ended {
            Termination::Clean
        } else {
            Termination::MaxTurns
        };
        self.settle(RunResult {
            final_message: self.last_assistant(&history),
            messages: history,
            turns,
            termination,
        });
    }

    fn compact_between_turns(&self, history: &mut Vec<Message>) {
        let Some(compactor) = &self.config.compactor else {
            return;
        };
        if !compactor.due(history) {
            return;
        }
        self.emit(Event::CompactionStart);
        let compaction = compactor.compact(history, self.cancel.done());
        self.emit(Event::CompactionEnd(compaction.clone()));
        let Compaction::Completed {
            history: replacement,
            ..
        } = compaction
        else {
            return;
        };
        *history = replacement;
        let request = Message::User(UserContent::Text(COMPACTED_REQUEST.to_string()));
        self.emit(Event::MessageStart(request.clone()));
        history.push(request.clone());
        self.emit(Event::MessageEnd(request));
    }

    fn last_assistant(&self, history: &[Message]) -> AssistantContent {
        history
            .iter()
            .rev()
            .find_map(|message| match message {
                Message::Assistant(content) => Some(content.clone()),
                _ => None,
            })
            .unwrap_or_else(|| self.content(StopReason::Stop, ""))
    }

    fn run_tool_calls(&self, assistant: &AssistantContent) -> (Vec<ToolResult>, bool) {
        let mut results = Vec::new();
        let mut live = true;
        for part in &assistant.parts {
            let ContentPart::ToolCall(call) = part else {
                continue;
            };
            let refusal = if assistant.stop_reason == StopReason::Length {
                format!("Tool call {:?} was not run: the reply hit the output token limit, so its arguments may be cut off. Call the tool again with complete arguments.", call.name)
            } else if call.name.is_empty() {
                let id = match call.id.as_str() {
                    "" => "with no id".to_string(),
                    id => format!("{id:?}"),
                };
                format!("Tool call {id} was not run: the reply named no tool, so there is nothing to run. Call a tool by name.")
            } else if call.id.is_empty() {
                format!("Tool call {:?} was not run: the reply gave it no id, so no answer could be matched to it. Call the tool again.", call.name)
            } else if !live {
                cancelled_reason(call)
            } else {
                let (result, answered) = self.await_tool_result(call);
                live = answered;
                results.push(result);
                continue;
            };
            results.push(error_result(call, refusal));
        }
        (results, live)
    }

    fn await_tool_result(&self, call: &ToolCall) -> (ToolResult, bool) {
        if self.cancel.is_cancelled() {
            return (error_result(call, cancelled_reason(call)), false);
        }
        let (waiter, answer) = bounded(1);
        self.state
            .lock()
            .unwrap()
            .pending
            .insert(call.id.clone(), (call.clone(), waiter));
        self.emit(Event::ToolCallRequested(call.clone()));
        select! {
            recv(answer) -> result => {
                if let (Ok(result), false) = (result, self.cancel.is_cancelled()) {
                    self.emit(Event::ToolCallResolved { call: call.clone(), result: result.clone() });
                    return (result, true);
                }
            }
            recv(self.cancel.done) -> _ => {
                self.state.lock().unwrap().pending.remove(&call.id);
            }
        }
        let result = error_result(call, cancelled_reason(call));
        self.emit(Event::ToolCallCancelled {
            call: call.clone(),
            result: result.clone(),
        });
        (result, false)
    }

    fn content(&self, stop_reason: StopReason, text: &str) -> AssistantContent {
        AssistantContent {
            parts: vec![ContentPart::Text(TextPart {
                text: text.to_string(),
            })],
            stop_reason,
            api: self.config.model.api.clone(),
            provider: self.config.model.provider.clone(),
            model: self.config.model.id.clone(),
        }
    }

    fn stream_turn(&self, history: &[Message]) -> (AssistantContent, Option<&'static str>) {
        let mut attempt = 0;
        loop {
            let outcome = self.stream_once(history);
            let retry = outcome.refusal.as_deref().is_some_and(retryable)
                && !outcome.shown
                && attempt < MAX_TURN_RETRIES;
            if !retry {
                return (outcome.assistant, outcome.closed_without);
            }
            let delay = or_default(self.config.retry_delay, DEFAULT_RETRY_DELAY) * (1 << attempt);
            select! {
                recv(self.cancel.done) -> _ => {
                    return (self.content(StopReason::Error, "the run was cancelled"), None);
                }
                default(delay) => attempt += 1,
            }
        }
    }

    fn stream_once(&self, history: &[Message]) -> Attempt {
        let attempt = self.cancel.child();
        let stalled = Arc::new(AtomicBool::new(false));
        let (kick, kicks) = bounded::<()>(1);
        let idle = or_default(self.config.idle_timeout, DEFAULT_IDLE_TIMEOUT);
        let mut limit = or_default(self.config.first_byte_timeout, DEFAULT_FIRST_BYTE_TIMEOUT);
        let (watched, flag) = (attempt.clone(), Arc::clone(&stalled));
        thread::spawn(move || loop {
            select! {
                recv(kicks) -> kicked => match kicked {
                    Ok(()) => limit = idle,
                    Err(_) => return,
                },
                recv(watched.done()) -> _ => return,
                default(limit) => {
                    flag.store(true, Ordering::SeqCst);
                    return watched.cancel();
                }
            }
        });
        let turn = self.config.streamer.stream(
            TurnRequest {
                model: self.config.model.clone(),
                messages: history.to_vec(),
                options: self.config.options.clone(),
            },
            attempt.done(),
        );
        let (mut assistant, mut refusal, mut shown, mut started) = (None, None, false, false);
        for event in turn.iter() {
            if !matches!(event, StreamEvent::Start { .. } | StreamEvent::Keepalive) {
                started = true;
                let _ = kick.try_send(());
            }
            match event {
                StreamEvent::TextDelta { delta, .. } => {
                    shown = true;
                    self.emit(Event::TextDelta(delta));
                }
                StreamEvent::ThinkingDelta { delta, .. } => {
                    shown = true;
                    self.emit(Event::ReasoningDelta(delta));
                }
                StreamEvent::Done { message } => assistant = Some(content_of(message)),
                StreamEvent::Error { reason } => refusal = Some(reason),
                _ => {}
            }
        }
        let stalled = stalled.load(Ordering::SeqCst);
        attempt.cancel();
        let ended = |assistant, closed_without, refusal| Attempt {
            assistant,
            closed_without,
            refusal,
            shown,
        };
        if let Some(assistant) = assistant {
            return ended(assistant, None, None);
        }
        if self.cancel.is_cancelled() {
            let cancelled = self.content(StopReason::Error, "the run was cancelled");
            return ended(cancelled, None, None);
        }
        if stalled
            && refusal
                .as_deref()
                .is_none_or(|reason| reason == PROVIDER_CANCELLED)
        {
            let reason = if started {
                IDLE_FAILURE
            } else {
                FIRST_BYTE_FAILURE
            };
            refusal = Some(reason.to_string());
        }
        if let Some(reason) = refusal {
            return ended(self.content(StopReason::Error, &reason), None, Some(reason));
        }
        let closed = self.content(StopReason::Error, CLOSED_WITHOUT_TERMINAL);
        ended(closed, Some(CLOSED_WITHOUT_TERMINAL), None)
    }
}

fn or_default(value: Duration, fallback: Duration) -> Duration {
    if value.is_zero() {
        fallback
    } else {
        value
    }
}

fn cancelled_reason(call: &ToolCall) -> String {
    format!(
        "Tool call {:?} was not run: the run was cancelled while it waited for a result.",
        call.name
    )
}

fn error_result(call: &ToolCall, reason: String) -> ToolResult {
    ToolResult {
        tool_call_id: call.id.clone(),
        tool_name: call.name.clone(),
        parts: vec![ContentPart::Text(TextPart { text: reason })],
        is_error: true,
    }
}

fn content_of(message: AssistantMessage) -> AssistantContent {
    AssistantContent {
        parts: message
            .content
            .into_iter()
            .map(|block| match block {
                AssistantBlock::Text(text) => ContentPart::Text(text),
                AssistantBlock::Thinking(thinking) => ContentPart::Thinking(thinking),
                AssistantBlock::ToolCall(call) => ContentPart::ToolCall(call),
            })
            .collect(),
        stop_reason: message.stop_reason,
        api: message.api,
        provider: message.provider,
        model: message.model,
    }
}
