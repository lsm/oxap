use oxap_adapter::{Error, OpenRequest, UnsupportedControl, CONTROL_UNSATISFIABLE};
use oxap_agent::Config;
use oxap_protocol::{ReasoningLevel, FEATURE_SESSION_REASONING};
use serde_json::Value;

use crate::input;

const DEFAULT_OUTPUT_TOKENS: u32 = 32_768;
const LEVELS: [ReasoningLevel; 6] = [
    ReasoningLevel::OFF,
    ReasoningLevel::LOW,
    ReasoningLevel::MEDIUM,
    ReasoningLevel::HIGH,
    ReasoningLevel::XHIGH,
    ReasoningLevel::MAX,
];

#[derive(Clone, Copy)]
enum Output {
    Auto,
    Max,
    Tokens(u32),
}

#[derive(Clone)]
pub(crate) struct Settings {
    pub(crate) reasoning: ReasoningLevel,
    context_window: Option<u32>,
    output: Output,
    pub(crate) asks_input: bool,
}

impl Settings {
    pub(crate) fn opened(base: &Config, request: &OpenRequest) -> Result<Self, Error> {
        let named = |key: &str| request.metadata.get("oxap").and_then(|oxap| oxap.get(key));
        let rounded = |asked: &str| match asked {
            "minimal" => runnable(&ReasoningLevel::LOW),
            asked => runnable(&asked.into()),
        };
        let thinking = named("thinking_level").and_then(Value::as_str);
        let host = base.options.reasoning_effort.as_deref().and_then(rounded);
        let reasoning = match request.reasoning_level.is_empty() {
            true => thinking.and_then(rounded).or(host),
            false => Some(level(&request.reasoning_level)?),
        };
        let output = match named("output") {
            Some(Value::String(text)) if text == "auto" => Some(Output::Auto),
            Some(Value::String(text)) if text == "max" => Some(Output::Max),
            Some(value) => tokens(value).map(Output::Tokens),
            None => None,
        };
        let host = base.options.max_tokens.map(Output::Tokens);
        Ok(Self {
            reasoning: reasoning.unwrap_or(ReasoningLevel::LOW),
            context_window: named("context_window").and_then(tokens),
            output: output.or(host).unwrap_or(Output::Auto),
            asks_input: input::offered(&request.metadata),
        })
    }

    pub(crate) fn apply(&self, config: &mut Config) {
        let model = &mut config.model;
        if let Some(window) = self.context_window {
            model.context_window = window;
        }
        let asked = match self.output {
            Output::Auto => DEFAULT_OUTPUT_TOKENS,
            Output::Max if model.max_tokens > 0 => model.max_tokens,
            Output::Max => DEFAULT_OUTPUT_TOKENS,
            Output::Tokens(count) => count,
        };
        let ceiling = (model.max_tokens > 0).then_some(model.max_tokens);
        config.options.max_tokens = Some(ceiling.map_or(asked, |most| asked.min(most)));
        config.raise_max_tokens_on_cut_off = matches!(self.output, Output::Auto);
        config.options.reasoning_effort = Some(self.reasoning.as_str().to_owned());
    }
}

pub(crate) fn level(asked: &ReasoningLevel) -> Result<ReasoningLevel, Error> {
    runnable(asked).ok_or_else(|| {
        Error::UnsupportedControl(Box::new(UnsupportedControl {
            feature: FEATURE_SESSION_REASONING.into(),
            reason: CONTROL_UNSATISFIABLE,
            field: "reasoning_level".into(),
            ..UnsupportedControl::default()
        }))
    })
}

fn runnable(asked: &ReasoningLevel) -> Option<ReasoningLevel> {
    LEVELS.into_iter().find(|known| known == asked)
}

fn tokens(value: &Value) -> Option<u32> {
    let count = value.as_u64().filter(|count| *count > 0)?;
    u32::try_from(count).ok()
}
