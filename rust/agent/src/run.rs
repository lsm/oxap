#[cfg(unix)]
use crate::mcp_session::McpDispatch;
use crate::retry_delay::retry_delay;
use crate::summarizer::{context_tokens, text_tokens};
use crate::watchdog::{or_default, Watchdog};
use crate::{
    classify, retryable, turn_outcome, Compaction, Compactor, ErrorClass, Event, Gate, Outcome,
    RunResult, Termination, ToolUsage, COMPACTED_REQUEST, REJECTED,
};
use crossbeam_channel::{bounded, select, Receiver, Sender};
use oxap_provider::{
    AssistantBlock, AssistantContent, AssistantMessage, ContentPart, Event as StreamEvent, Message,
    Model, StopReason, StreamOptions, TextPart, Tool, ToolCall, ToolResult, Usage, UserContent,
};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const EVENT_BUFFER: usize = 64;
const FULL_WINDOW_OUTPUT_TOKENS: u64 = 1024;
const CLOSED_WITHOUT_TERMINAL: &str = "the provider stream closed without a terminal event";
const MAX_TURN_RETRIES: u32 = 2;
const DEFAULT_RETRY_DELAY: Duration = Duration::from_secs(1);
pub(crate) const DEFAULT_MAX_RETRY_DELAY: Duration = Duration::from_secs(60);
const WITHHELD_RESULT: &str =
    "[This tool result was too large for the model's context window and was withheld.]";
const MIN_WITHHELD_RESULT_BYTES: usize = 4096;
const MAX_WITHHELD_RESULTS: usize = 4;
pub const INPUT_DROPPED: &str =
    "the new input did not fit the model's context window and was not kept";
pub const SKIPPED_FOR_STEERING: &str = "Skipped due to queued user message.";
pub const CONTINUE_REQUEST: &str =
    "Your last reply was cut off at the output limit. Continue from exactly where it stopped.";

pub type Queue = Arc<dyn Fn() -> Vec<Message> + Send + Sync>;
pub type Notice = Arc<dyn Fn() -> Option<Message> + Send + Sync>;
pub type Rewrite = Arc<dyn Fn(Vec<Message>) -> Vec<Message> + Send + Sync>;
pub type NextModel = Arc<dyn Fn() -> Option<Model> + Send + Sync>;
pub type ArgsRewrite = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;
pub type OutputMiddleware = Arc<dyn Fn(&ToolCall, &mut ToolResult) + Send + Sync>;
pub type ApiKey = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThinkingBudgets {
    pub minimal: Option<u32>,
    pub low: Option<u32>,
    pub medium: Option<u32>,
    pub high: Option<u32>,
    pub xhigh: Option<u32>,
    pub max: Option<u32>,
}

struct Attempt {
    assistant: AssistantContent,
    closed_without: Option<&'static str>,
    refusal: Option<String>,
    shown: bool,
    usage: Usage,
}

#[derive(Clone)]
pub struct Cancel {
    sender: Arc<Mutex<Option<Sender<()>>>>,
    done: Receiver<()>,
    parent: Option<Arc<Cancel>>,
}

impl Cancel {
    pub fn new() -> Self {
        let (sender, done) = bounded(0);
        Cancel {
            sender: Arc::new(Mutex::new(Some(sender))),
            done,
            parent: None,
        }
    }

    pub fn cancel(&self) {
        self.sender.lock().unwrap().take();
    }

    pub fn is_cancelled(&self) -> bool {
        let parent = self.parent.as_ref();
        self.sender.lock().unwrap().is_none() || parent.is_some_and(|parent| parent.is_cancelled())
    }

    pub fn done(&self) -> Receiver<()> {
        self.done.clone()
    }

    fn child(&self) -> Cancel {
        let child = Cancel {
            parent: Some(Arc::new(self.clone())),
            ..Cancel::new()
        };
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

    pub(crate) fn linked(parent: Receiver<()>) -> Cancel {
        let child = Cancel::new();
        let (own, link) = (child.done(), child.clone());
        thread::spawn(move || {
            select! {
                recv(parent) -> _ => link.cancel(),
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

#[derive(Default)]
pub struct TurnRequest {
    pub model: Model,
    pub system_prompt: Option<String>,
    pub messages: Vec<Message>,
    pub tools: Vec<Tool>,
    pub options: StreamOptions,
    pub api_key: Option<String>,
    pub session_id: Option<String>,
    pub thinking_budgets: Option<ThinkingBudgets>,
    pub max_retry_delay: Duration,
}

pub trait Streamer: Send + Sync {
    fn stream(&self, request: TurnRequest, done: Receiver<()>) -> Receiver<StreamEvent>;
}

#[derive(Clone)]
pub struct Config {
    pub model: Model,
    pub system_prompt: Option<String>,
    pub streamer: Arc<dyn Streamer>,
    pub options: StreamOptions,
    pub tools: Vec<Tool>,
    pub compact_tool_output: bool,
    pub max_iterations: usize,
    pub retry_delay: Duration,
    pub max_retry_delay: Duration,
    pub first_byte_timeout: Duration,
    pub idle_timeout: Duration,
    pub compactor: Option<Arc<dyn Compactor>>,
    pub gate: Option<Arc<dyn Gate>>,
    pub steering_messages: Option<Queue>,
    pub follow_up_messages: Option<Queue>,
    pub prompts_are_steering: bool,
    pub notice: Option<Notice>,
    pub transform_context: Option<Rewrite>,
    pub convert_to_llm: Option<Rewrite>,
    pub next_model: Option<NextModel>,
    pub tool_output_middleware: Option<OutputMiddleware>,
    pub rewrite_tool_args: Option<ArgsRewrite>,
    pub raise_max_tokens_on_cut_off: bool,
    pub api_key: Option<String>,
    pub get_api_key: Option<ApiKey>,
    pub session_id: Option<String>,
    pub thinking_budgets: Option<ThinkingBudgets>,
}

impl Config {
    pub fn new(model: Model, streamer: Arc<dyn Streamer>) -> Self {
        Config {
            model,
            streamer,
            system_prompt: None,
            options: StreamOptions::default(),
            tools: Vec::new(),
            compact_tool_output: false,
            max_iterations: 0,
            retry_delay: Duration::ZERO,
            max_retry_delay: Duration::ZERO,
            first_byte_timeout: Duration::ZERO,
            idle_timeout: Duration::ZERO,
            compactor: None,
            gate: None,
            steering_messages: None,
            follow_up_messages: None,
            prompts_are_steering: false,
            notice: None,
            transform_context: None,
            convert_to_llm: None,
            next_model: None,
            tool_output_middleware: None,
            rewrite_tool_args: None,
            raise_max_tokens_on_cut_off: false,
            api_key: None,
            get_api_key: None,
            session_id: None,
            thinking_budgets: None,
        }
    }
}

#[derive(Default)]
struct State {
    result: Option<RunResult>,
    err: Option<String>,
    pending: HashMap<String, (ToolCall, Sender<ToolResult>)>,
}

struct Looper {
    config: Config,
    #[cfg(unix)]
    mcp: Option<Arc<McpDispatch>>,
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
        #[cfg(unix)]
        {
            Self::start_with_dispatch(parent, config, prompts, None)
        }
        #[cfg(not(unix))]
        {
            Self::start_with_dispatch(parent, config, prompts)
        }
    }

    pub(crate) fn start_with_dispatch(
        parent: Cancel,
        config: Config,
        prompts: Vec<Message>,
        #[cfg(unix)] mcp: Option<Arc<McpDispatch>>,
    ) -> Run {
        let cancel = parent.child();
        let (sender, events) = bounded(EVENT_BUFFER);
        let (finished_sender, finished) = bounded(0);
        let state = Arc::new(Mutex::new(State::default()));
        let mut looper = Looper {
            config,
            #[cfg(unix)]
            mcp,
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

    fn run_loop(&mut self, prompts: Vec<Message>) {
        let mut history = Vec::new();
        self.append(&mut history, prompts, self.config.prompts_are_steering);
        if history.is_empty() {
            return self.fail("a run needs at least one message to answer");
        }
        self.emit(Event::AgentStart);
        let mut turns = 0;
        let mut usage = Usage::default();
        let mut cut_off_tool_turns = 0;
        let mut ended = false;
        let mut withheld = Vec::new();
        while self.config.max_iterations == 0 || turns < self.config.max_iterations {
            if self.cancel.is_cancelled() {
                ended = true;
                break;
            }
            if turns > 0 {
                self.switch_model();
                self.compact_between_turns(&mut history);
                if self.cancel.is_cancelled() {
                    break;
                }
            }
            let steering = self.take(&self.config.steering_messages);
            self.append(&mut history, steering, true);
            self.append_notice(&mut history);
            self.emit(Event::TurnStart);
            let Attempt {
                assistant,
                closed_without,
                refusal,
                shown,
                usage: spent,
            } = self.stream_turn(&history, &mut withheld);
            let refusal = refusal.filter(|reason| !shown && dropped_input(reason, &history));
            let assistant = match refusal {
                Some(reason) => {
                    self.content(StopReason::Error, &format!("{reason} ({INPUT_DROPPED})"))
                }
                None => assistant,
            };
            turns += 1;
            add_usage(&mut usage, &spent);
            history.push(Message::Assistant(assistant.clone()));
            if let Some(reason) = closed_without {
                self.emit(Event::TurnEnd(assistant));
                if !self.cancel.is_cancelled() {
                    return self.fail(reason);
                }
                break;
            }
            let raised = self.raise_output(&assistant);
            let outcome = turn_outcome(&assistant, cut_off_tool_turns);
            if outcome == Outcome::CalledTools && assistant.stop_reason == StopReason::Length {
                cut_off_tool_turns += 1;
            } else {
                cut_off_tool_turns = 0;
            }
            if outcome != Outcome::CalledTools {
                self.emit(Event::TurnEnd(assistant));
                if outcome == Outcome::Answered && raised {
                    let request = Message::User(UserContent::Text(CONTINUE_REQUEST.to_string()));
                    self.append(&mut history, vec![request], false);
                    continue;
                }
                if outcome == Outcome::Answered && self.queued(&mut history) {
                    continue;
                }
                ended = true;
                break;
            }
            let (results, steering, live) = self.run_tool_calls(&assistant);
            self.emit(Event::TurnEnd(assistant));
            self.append(
                &mut history,
                results.into_iter().map(Message::ToolResult).collect(),
                false,
            );
            self.append(&mut history, steering, true);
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
            usage,
            termination,
        });
    }

    fn raise_output(&mut self, assistant: &AssistantContent) -> bool {
        if !self.config.raise_max_tokens_on_cut_off || assistant.stop_reason != StopReason::Length {
            return false;
        }
        let limit = self.config.model.max_tokens;
        match self.config.options.max_tokens {
            Some(requested) if requested < limit => {
                self.config.options.max_tokens = Some(limit);
                true
            }
            _ => false,
        }
    }

    fn switch_model(&mut self) {
        let Some(model) = self.config.next_model.as_ref().and_then(|next| next()) else {
            return;
        };
        if let Some(requested) = self.config.options.max_tokens {
            if model.max_tokens > 0 && requested > model.max_tokens {
                self.config.options.max_tokens = Some(model.max_tokens);
            }
        }
        self.config.model = model;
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
        self.append(history, vec![request], false);
    }

    fn append(&self, history: &mut Vec<Message>, messages: Vec<Message>, steering: bool) {
        for message in messages {
            self.emit(Event::MessageStart(message.clone()));
            history.push(message.clone());
            self.emit(Event::MessageEnd { message, steering });
        }
    }

    fn take(&self, queue: &Option<Queue>) -> Vec<Message> {
        queue.as_ref().map(|queue| queue()).unwrap_or_default()
    }

    fn queued(&self, history: &mut Vec<Message>) -> bool {
        let steering = self.take(&self.config.steering_messages);
        if !steering.is_empty() {
            self.append(history, steering, true);
            return true;
        }
        if self.append_notice(history) {
            return true;
        }
        let follow_ups = self.take(&self.config.follow_up_messages);
        let any = !follow_ups.is_empty();
        self.append(history, follow_ups, false);
        any
    }

    fn append_notice(&self, history: &mut Vec<Message>) -> bool {
        let Some(notice) = self.config.notice.as_ref().and_then(|notice| notice()) else {
            return false;
        };
        self.append(history, vec![notice], false);
        true
    }

    fn request(&self, history: &[Message], withheld: &[String]) -> Vec<Message> {
        let mut messages = history.to_vec();
        for message in &mut messages {
            if let Message::ToolResult(result) = message {
                if withheld.contains(&result.tool_call_id) {
                    result.parts = vec![ContentPart::Text(TextPart {
                        text: WITHHELD_RESULT.to_string(),
                    })];
                    result.details = None;
                }
            }
        }
        for rewrite in [&self.config.transform_context, &self.config.convert_to_llm]
            .into_iter()
            .flatten()
        {
            messages = rewrite(messages);
        }
        messages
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

    fn run_tool_calls(
        &self,
        assistant: &AssistantContent,
    ) -> (Vec<ToolResult>, Vec<Message>, bool) {
        let mut results = Vec::new();
        let mut steering = Vec::new();
        let mut live = true;
        for part in &assistant.parts {
            let ContentPart::ToolCall(call) = part else {
                continue;
            };
            let skipped = !steering.is_empty();
            let mut reported = true;
            let refusal = if skipped {
                SKIPPED_FOR_STEERING.to_string()
            } else if assistant.stop_reason == StopReason::Length {
                format!("Tool call {:?} was not run: the reply hit the output token limit, so its arguments may be cut off. Call the tool again with complete arguments.", call.name)
            } else if call.name.is_empty() {
                let id = match call.id.as_str() {
                    "" => "with no id".to_string(),
                    id => format!("{id:?}"),
                };
                format!("Tool call {id} was not run: the reply named no tool, so there is nothing to run. Call a tool by name.")
            } else if call.id.is_empty() {
                format!("Tool call {:?} was not run: the reply gave it no id, so no answer could be matched to it. Call the tool again.", call.name)
            } else if !live || self.cancel.is_cancelled() {
                live = false;
                reported = false;
                cancelled_reason(call)
            } else {
                if self.config.gate.is_some() {
                    self.emit(Event::ToolCallGated(call.clone()));
                }
                let call = self.rewritten(call);
                let approved = self.approves(&call);
                let call = self.compacted(call);
                let (result, answered) = if approved {
                    self.await_tool_result(&call)
                } else {
                    let rejected = error_result(&call, REJECTED.to_string());
                    self.finish_tool_result(&call, Some(rejected))
                };
                live = answered;
                results.push(result);
                if live && approved {
                    steering = self.take(&self.config.steering_messages);
                }
                continue;
            };
            let refused = error_result(call, refusal);
            let (result, usage) = match skipped {
                true => (refused, ToolUsage::default()),
                false => self.measured(call, refused),
            };
            if reported {
                let (call, result) = (call.clone(), result.clone());
                self.emit(Event::ToolCallRefused {
                    call,
                    result,
                    usage,
                });
            }
            results.push(result);
        }
        (results, steering, live)
    }

    fn measured(&self, call: &ToolCall, raw: ToolResult) -> (ToolResult, ToolUsage) {
        let (raw_bytes, _) = result_size(call, &raw);
        let result = self.shaped(call, raw);
        let (returned_bytes, estimated_tokens) = result_size(call, &result);
        let usage = ToolUsage {
            raw_bytes,
            returned_bytes,
            estimated_tokens,
        };
        (result, usage)
    }

    fn rewritten(&self, call: &ToolCall) -> ToolCall {
        let mut call = call.clone();
        let rewrite = self.config.rewrite_tool_args.as_ref();
        if let Some(arguments) = rewrite.and_then(|rewrite| rewrite(&call.name, &call.arguments)) {
            call.arguments = arguments;
        }
        call
    }

    fn compacted(&self, mut call: ToolCall) -> ToolCall {
        let compacts = self.config.compact_tool_output
            && self.config.tools.iter().any(|tool| {
                tool.name == call.name
                    && tool
                        .parameters
                        .get("properties")
                        .and_then(Value::as_object)
                        .is_some_and(|properties| properties.contains_key("compact_output"))
            });
        if let Some(arguments) = compacts
            .then(|| with_compact_output(&call.arguments))
            .flatten()
        {
            call.arguments = arguments;
        }
        call
    }

    fn approves(&self, call: &ToolCall) -> bool {
        self.config
            .gate
            .as_ref()
            .is_none_or(|gate| gate.approves(call))
    }

    fn shaped(&self, call: &ToolCall, mut result: ToolResult) -> ToolResult {
        if let Some(middleware) = &self.config.tool_output_middleware {
            middleware(call, &mut result);
        }
        result
    }

    fn await_tool_result(&self, call: &ToolCall) -> (ToolResult, bool) {
        if self.cancel.is_cancelled() {
            return (
                self.shaped(call, error_result(call, cancelled_reason(call))),
                false,
            );
        }
        #[cfg(unix)]
        if let Some(dispatch) = self.mcp.as_ref().filter(|mcp| mcp.handles(&call.name)) {
            let answer = dispatch
                .call(call, &self.cancel)
                .unwrap_or_else(|reason| error_result(call, reason));
            return self.finish_tool_result(call, Some(answer));
        }
        let (waiter, answer) = bounded(1);
        self.state
            .lock()
            .unwrap()
            .pending
            .insert(call.id.clone(), (call.clone(), waiter));
        self.emit(Event::ToolCallRequested(call.clone()));
        let result = select! {
            recv(answer) -> result => result.ok(),
            recv(self.cancel.done) -> _ => {
                self.state.lock().unwrap().pending.remove(&call.id);
                None
            }
        };
        self.finish_tool_result(call, result)
    }

    fn finish_tool_result(
        &self,
        call: &ToolCall,
        result: Option<ToolResult>,
    ) -> (ToolResult, bool) {
        if let (Some(result), false) = (result, self.cancel.is_cancelled()) {
            let (result, usage) = self.measured(call, result);
            self.emit(Event::ToolCallResolved {
                call: call.clone(),
                result: result.clone(),
                usage,
            });
            return (result, true);
        }
        let result = self.shaped(call, error_result(call, cancelled_reason(call)));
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

    fn stream_turn(&self, history: &[Message], withheld: &mut Vec<String>) -> Attempt {
        let mut attempt = 0;
        loop {
            let outcome = self.stream_once(history, withheld);
            let refused = outcome.refusal.as_deref().filter(|_| !outcome.shown);
            if refused.is_some_and(|reason| classify(reason) == ErrorClass::ContextOverflow) {
                if !withhold_largest(history, withheld) {
                    return outcome;
                }
                attempt += 1;
                continue;
            }
            let retry = outcome.refusal.as_deref().is_some_and(retryable)
                && !outcome.shown
                && attempt < MAX_TURN_RETRIES;
            if !retry {
                return outcome;
            }
            let limit = or_default(self.config.max_retry_delay, DEFAULT_MAX_RETRY_DELAY);
            let backoff = or_default(self.config.retry_delay, DEFAULT_RETRY_DELAY) * (1 << attempt);
            let asked = outcome.refusal.as_deref().and_then(retry_delay);
            let delay = backoff.min(limit).max(asked.unwrap_or_default().min(limit));
            select! {
                recv(self.cancel.done) -> _ => {
                    return Attempt {
                        assistant: self.content(StopReason::Error, "the run was cancelled"),
                        refusal: None,
                        ..outcome
                    };
                }
                default(delay) => attempt += 1,
            }
        }
    }

    fn api_key(&self) -> Option<String> {
        let source = self.config.get_api_key.as_ref();
        source
            .and_then(|key| key(&self.config.model.provider))
            .or_else(|| self.config.api_key.clone())
    }

    fn stream_once(&self, history: &[Message], withheld: &[String]) -> Attempt {
        let mut watch = Watchdog::start(
            self.cancel.child(),
            self.config.first_byte_timeout,
            self.config.idle_timeout,
        );
        let request = TurnRequest {
            model: self.config.model.clone(),
            system_prompt: self.config.system_prompt.clone(),
            messages: self.request(history, withheld),
            tools: self.config.tools.clone(),
            options: self.config.options.clone(),
            api_key: self.api_key(),
            session_id: self.config.session_id.clone(),
            thinking_budgets: self.config.thinking_budgets,
            max_retry_delay: or_default(self.config.max_retry_delay, DEFAULT_MAX_RETRY_DELAY),
        };
        let prompt = context_tokens(&request);
        self.emit(Event::ContextUsage(prompt));
        let request = TurnRequest {
            options: StreamOptions {
                max_tokens: output_limit(&request.model, request.options.max_tokens, prompt),
                ..request.options.clone()
            },
            ..request
        };
        let turn = self.config.streamer.stream(request, watch.done());
        let (mut assistant, mut refusal, mut shown) = (None, None, false);
        let mut usage = Usage::default();
        for event in turn.iter() {
            watch.saw(&event);
            match event {
                StreamEvent::TextDelta { delta, .. } => {
                    shown = true;
                    self.emit(Event::TextDelta(delta));
                }
                StreamEvent::ThinkingDelta { delta, .. } => {
                    shown = true;
                    self.emit(Event::ReasoningDelta(delta));
                }
                StreamEvent::Done { message } => {
                    usage = message.usage;
                    assistant = Some(content_of(message));
                }
                StreamEvent::Error { reason } => refusal = Some(reason),
                _ => {}
            }
        }
        let refusal = watch.finish(refusal);
        let ended = |assistant, closed_without, refusal| Attempt {
            assistant,
            closed_without,
            refusal,
            shown,
            usage,
        };
        if let Some(assistant) = assistant {
            self.emit(Event::ReplyEnd(usage));
            return ended(assistant, None, None);
        }
        if self.cancel.is_cancelled() {
            let cancelled = self.content(StopReason::Error, "the run was cancelled");
            return ended(cancelled, None, None);
        }
        if let Some(reason) = refusal {
            return ended(self.content(StopReason::Error, &reason), None, Some(reason));
        }
        let closed = self.content(StopReason::Error, CLOSED_WITHOUT_TERMINAL);
        ended(closed, Some(CLOSED_WITHOUT_TERMINAL), None)
    }
}

fn add_usage(total: &mut Usage, spent: &Usage) {
    for (sum, part) in [
        (&mut total.input_tokens, spent.input_tokens),
        (&mut total.output_tokens, spent.output_tokens),
        (&mut total.total_tokens, spent.total_tokens),
        (&mut total.cache_read_tokens, spent.cache_read_tokens),
        (&mut total.cache_write_tokens, spent.cache_write_tokens),
    ] {
        *sum = sum.saturating_add(part);
    }
    for (sum, part) in [
        (&mut total.cost.input, spent.cost.input),
        (&mut total.cost.output, spent.cost.output),
        (&mut total.cost.cache_read, spent.cost.cache_read),
        (&mut total.cost.cache_write, spent.cost.cache_write),
        (&mut total.cost.total, spent.cost.total),
    ] {
        *sum += part;
    }
}

fn dropped_input(reason: &str, history: &[Message]) -> bool {
    classify(reason) == ErrorClass::ContextOverflow
        && matches!(history.last(), Some(Message::User(_)))
}

fn withhold_largest(history: &[Message], withheld: &mut Vec<String>) -> bool {
    if withheld.len() == MAX_WITHHELD_RESULTS {
        return false;
    }
    let largest = history
        .iter()
        .filter_map(|message| match message {
            Message::ToolResult(result) if !withheld.contains(&result.tool_call_id) => {
                Some((result_bytes(result), result))
            }
            _ => None,
        })
        .filter(|(bytes, _)| *bytes >= MIN_WITHHELD_RESULT_BYTES)
        .rev()
        .max_by_key(|(bytes, _)| *bytes);
    let Some((_, result)) = largest else {
        return false;
    };
    withheld.push(result.tool_call_id.clone());
    true
}

fn result_bytes(result: &ToolResult) -> usize {
    let part_bytes = |part: &ContentPart| match part {
        ContentPart::Text(text) => text.text.len(),
        ContentPart::Image(image) => image.data.len(),
        _ => 0,
    };
    result.parts.iter().map(part_bytes).sum()
}

fn cancelled_reason(call: &ToolCall) -> String {
    format!(
        "Tool call {:?} was not run: the run was cancelled while it waited for a result.",
        call.name
    )
}

fn result_size(call: &ToolCall, result: &ToolResult) -> (u64, u64) {
    let details = result
        .details
        .as_ref()
        .map(Value::to_string)
        .unwrap_or_default();
    let texts = [call.arguments.as_str(), details.as_str()]
        .map(|text| (text.len() as u64, text_tokens(text)));
    let parts = result.parts.iter().map(|part| match part {
        ContentPart::Text(text) => (text.text.len() as u64, text_tokens(&text.text)),
        ContentPart::Image(image) => ((image.data.len() + image.media_type.len()) as u64, 850),
        _ => (0, 0),
    });
    let sum = |(bytes, tokens), (more, spent)| (bytes + more, tokens + spent);
    texts.into_iter().chain(parts).fold((0, 0), sum)
}

fn error_result(call: &ToolCall, reason: String) -> ToolResult {
    ToolResult {
        tool_call_id: call.id.clone(),
        tool_name: call.name.clone(),
        parts: vec![ContentPart::Text(TextPart { text: reason })],
        is_error: true,
        ..ToolResult::default()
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

fn with_compact_output(arguments: &str) -> Option<String> {
    let body = arguments.trim_end().strip_suffix('}')?;
    let inner = body.trim_start().strip_prefix('{')?;
    let (mut depth, mut members) = (0usize, 0usize);
    let (mut in_string, mut escaped, mut expect_key, mut start) = (false, false, true, 0);
    for (at, byte) in inner.bytes().enumerate() {
        if in_string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => {
                    in_string = false;
                    if expect_key {
                        let key: String = serde_json::from_str(&inner[start - 1..=at]).ok()?;
                        if key == "compact_output" {
                            return None;
                        }
                        expect_key = false;
                        members += 1;
                    }
                }
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => (in_string, start) = (true, at + 1),
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.checked_sub(1)?,
            b',' if depth == 0 => expect_key = true,
            _ => {}
        }
    }
    if in_string || depth != 0 {
        return None;
    }
    let separator = if members == 0 { "" } else { "," };
    Some(format!("{body}{separator}\"compact_output\":true}}"))
}

fn output_limit(model: &Model, requested: Option<u32>, prompt: u64) -> Option<u32> {
    let wanted = u64::from(requested.unwrap_or(model.max_tokens));
    let window = u64::from(model.context_window);
    if window == 0 || wanted == 0 {
        return requested;
    }
    let headroom = FULL_WINDOW_OUTPUT_TOKENS.max(window / 64);
    let used = prompt.saturating_add(prompt / 3).saturating_add(headroom);
    if window <= used {
        return u32::try_from(wanted.min(FULL_WINDOW_OUTPUT_TOKENS)).ok();
    }
    let room = window - used;
    match room >= wanted {
        true => requested,
        false => u32::try_from(room).ok(),
    }
}
