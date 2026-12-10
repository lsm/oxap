use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;
use std::thread;

use crossbeam_channel::{bounded, Receiver, TryRecvError};
use oxap_inference_serve::{Failure, Runner, Turn, CODE_ABORTED, REASON_CANCELLED};
use oxap_provider::{
    anthropic_thinking_for_level, is_command_code_model, is_deepseek_model, AnthropicOptions,
    Context, Event as StreamEvent, Model, StreamOptions,
};

use crate::{Streamer, ThinkingBudgets, TurnRequest};

const EVENT_BUFFER: usize = 64;
const OPENCODE_GATEWAYS: [&str; 2] = ["opencode-zen", "opencode-go"];

pub type CurrentRunner = Arc<dyn Fn() -> Arc<Runner> + Send + Sync>;

#[derive(Clone)]
pub struct ProviderStreamer {
    runner: CurrentRunner,
}

impl ProviderStreamer {
    pub fn new(runner: impl Fn() -> Arc<Runner> + Send + Sync + 'static) -> Self {
        ProviderStreamer {
            runner: Arc::new(runner),
        }
    }
}

impl Streamer for ProviderStreamer {
    fn stream(&self, request: TurnRequest, done: Receiver<()>) -> Receiver<StreamEvent> {
        let runner = (self.runner)();
        let (out, events) = bounded(EVENT_BUFFER);
        thread::spawn(move || {
            let abandoned = Cell::new(false);
            let cancelled =
                || abandoned.get() || !matches!(done.try_recv(), Err(TryRecvError::Empty));
            let mut send = |event| abandoned.set(out.send(event).is_err());
            let outcome = turn_of(&runner, request)
                .and_then(|turn| runner.transmit(turn, &cancelled, &mut send));
            if let Err(failure) = outcome {
                send(StreamEvent::Error {
                    reason: reason_of(failure),
                });
            }
        });
        events
    }
}

fn reason_of(failure: Failure) -> String {
    match failure.code {
        CODE_ABORTED => REASON_CANCELLED.into(),
        _ => failure.message,
    }
}

fn turn_of(runner: &Runner, request: TurnRequest) -> Result<Turn, Failure> {
    let conversation = Context {
        messages: request.messages,
        system_prompt: request.system_prompt,
        tools: request.tools,
    };
    let model = with_base_url(runner, request.model);
    let key = request.api_key.filter(|key| !key.is_empty());
    let mut turn = runner.turn(model, conversation, key)?;
    let level = request.options.reasoning_effort.clone();
    turn.anthropic = anthropic_options(&request.options, request.thinking_budgets);
    turn.options = request.options;
    if let Some(level) = level {
        let effort = reasoning_effort(&level, &turn.model).to_owned();
        turn.responses.reasoning_enabled = level != "off";
        turn.responses.reasoning_effort = Some(effort.clone());
        if !turn.model.api.starts_with("google-") {
            turn.options.reasoning_effort = Some(effort);
        }
    }
    turn.responses.session_id = request.session_id.clone();
    turn.session_id = request.session_id;
    turn.max_retry_delay_ms = u64::try_from(request.max_retry_delay.as_millis()).ok();
    Ok(turn)
}

fn with_base_url(runner: &Runner, mut model: Model) -> Model {
    if model.base_url.is_none() {
        let (catalog, environment) = (&runner.catalog, &runner.environment);
        let region = catalog.resolve_region(environment, &model.provider);
        model.base_url =
            catalog.resolve_base_url(environment, &model.provider, &model.api, &region);
    }
    model
}

fn anthropic_options(
    options: &StreamOptions,
    budgets: Option<ThinkingBudgets>,
) -> AnthropicOptions {
    let budgets = budgets.unwrap_or_default();
    let budgets: HashMap<String, u32> = [
        ("minimal", budgets.minimal),
        ("low", budgets.low),
        ("medium", budgets.medium),
        ("high", budgets.high),
        ("xhigh", budgets.xhigh),
        ("max", budgets.max),
    ]
    .into_iter()
    .filter_map(|(level, budget)| Some((level.to_owned(), budget?)))
    .collect();
    let level = options.reasoning_effort.as_deref().unwrap_or_default();
    AnthropicOptions {
        max_tokens: options.max_tokens,
        temperature: options.temperature,
        tool_choice: options.tool_choice.clone(),
        ..anthropic_thinking_for_level(level, &budgets)
    }
}

fn reasoning_effort<'a>(level: &'a str, model: &Model) -> &'a str {
    let named_by_provider = OPENCODE_GATEWAYS.contains(&model.provider.as_str())
        || is_command_code_model(model)
        || (is_deepseek_model(model) && level != "off");
    if named_by_provider {
        return level;
    }
    let minor = model
        .id
        .strip_prefix("gpt-5.")
        .and_then(|rest| rest.bytes().next())
        .filter(u8::is_ascii_digit);
    match level {
        "off" if minor >= Some(b'1') => "none",
        "off" | "minimal" => "low",
        "xhigh" | "max" if minor >= Some(b'2') || model.id.contains("codex-max") => "xhigh",
        "xhigh" | "max" => "high",
        level => level,
    }
}
