use crate::{Event, RunResult, Termination};
use crossbeam_channel::{bounded, select, Receiver, Sender};
use oxap_provider::{
    AssistantBlock, AssistantContent, AssistantMessage, ContentPart, Event as StreamEvent, Message,
    Model, StopReason, StreamOptions, TextPart,
};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const EVENT_BUFFER: usize = 64;
const CLOSED_WITHOUT_TERMINAL: &str = "the provider stream closed without a terminal event";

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
}

#[derive(Default)]
struct State {
    result: Option<RunResult>,
    err: Option<String>,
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
        if self.cancel.is_cancelled() {
            return self.settle(RunResult {
                final_message: self.content(StopReason::Stop, ""),
                messages: history,
                turns: 0,
                termination: Termination::Cancelled,
            });
        }
        self.emit(Event::TurnStart);
        let (assistant, closed_without) = self.stream_once(&history);
        history.push(Message::Assistant(assistant.clone()));
        self.emit(Event::TurnEnd(assistant.clone()));
        let cancelled = self.cancel.is_cancelled();
        if let (Some(reason), false) = (closed_without, cancelled) {
            return self.fail(reason);
        }
        self.settle(RunResult {
            messages: history,
            final_message: assistant,
            turns: 1,
            termination: if cancelled {
                Termination::Cancelled
            } else {
                Termination::Clean
            },
        });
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

    fn stream_once(&self, history: &[Message]) -> (AssistantContent, Option<&'static str>) {
        let turn = self.config.streamer.stream(
            TurnRequest {
                model: self.config.model.clone(),
                messages: history.to_vec(),
                options: self.config.options.clone(),
            },
            self.cancel.done(),
        );
        let mut assistant = None;
        let mut refusal = None;
        for event in turn.iter() {
            match event {
                StreamEvent::TextDelta { delta, .. } => self.emit(Event::TextDelta(delta)),
                StreamEvent::ThinkingDelta { delta, .. } => self.emit(Event::ReasoningDelta(delta)),
                StreamEvent::Done { message } => assistant = Some(content_of(message)),
                StreamEvent::Error { reason } => refusal = Some(reason),
                _ => {}
            }
        }
        if let Some(assistant) = assistant {
            return (assistant, None);
        }
        if self.cancel.is_cancelled() {
            return (
                self.content(StopReason::Error, "the run was cancelled"),
                None,
            );
        }
        if let Some(reason) = refusal {
            return (self.content(StopReason::Error, &reason), None);
        }
        let closed = self.content(StopReason::Error, CLOSED_WITHOUT_TERMINAL);
        (closed, Some(CLOSED_WITHOUT_TERMINAL))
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
