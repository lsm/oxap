use oxap_adapter::{Error, OpenRequest, UnsupportedControl, CONTROL_UNSATISFIABLE};
use oxap_agent::Config;
use oxap_protocol::{
    CompactionPolicy, ReasoningLevel, FEATURE_COMPACTION_POLICY, FEATURE_SESSION_REASONING,
};
use oxap_provider::Model;
use oxap_provider_catalog::Catalog;
use serde_json::{Map, Value};

use crate::input;

const DEFAULT_OUTPUT_TOKENS: u32 = 32_768;
const SUMMARY_TOKENS: u64 = 20_000;
const REPLY_ROOM_TOKENS: u32 = 32_000;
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
    pub(crate) policy: Option<CompactionPolicy>,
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
        let output = named("output").and_then(output);
        let host = base.options.max_tokens.map(Output::Tokens);
        Ok(Self {
            reasoning: reasoning.unwrap_or(ReasoningLevel::LOW),
            policy: request.compaction_policy.clone(),
            context_window: named("context_window").and_then(tokens),
            output: output.or(host).unwrap_or(Output::Auto),
            asks_input: input::offered(&request.metadata),
        })
    }

    pub(crate) fn live(
        &self,
        reasoning: ReasoningLevel,
        model: &Model,
        extensions: &Map<String, Value>,
    ) -> Result<Self, Error> {
        let named = |key: &str| extensions.get("oxap").and_then(|oxap| oxap.get(key));
        let above = |asked: u32, most: u32| most > 0 && asked > most;
        let context_window = match named("context_window") {
            None => self.context_window,
            Some(Value::Null) => None,
            Some(value) => match tokens(value) {
                Some(asked) if above(asked, ceiling(model)) => {
                    return Err(refused("context_window is above the model's window"))
                }
                Some(asked) => Some(asked),
                None => {
                    return Err(refused(
                        "context_window must be a positive token count or null",
                    ))
                }
            },
        };
        let output = match named("output").map(output) {
            None => self.output,
            Some(Some(Output::Tokens(asked))) if above(asked, model.max_tokens) => {
                return Err(refused("output is above the model's output limit"))
            }
            Some(Some(asked)) => asked,
            Some(None) => return Err(refused("output must be auto, max or a token count")),
        };
        Ok(Self {
            reasoning,
            context_window,
            output,
            ..self.clone()
        })
    }

    pub(crate) fn apply(&self, config: &mut Config) {
        let model = &mut config.model;
        model.context_window = self.window(model);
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

    fn window(&self, model: &Model) -> u32 {
        window_on(self.context_window, ceiling(model), model.context_window)
    }

    pub(crate) fn compact_at(
        &self,
        policy: &CompactionPolicy,
        model: &Model,
    ) -> Result<Option<u64>, Error> {
        let window = u64::from(self.window(model));
        let reply = match model.max_tokens {
            0 => REPLY_ROOM_TOKENS,
            most => most.min(REPLY_ROOM_TOKENS),
        };
        let reserve = (window / 5).max(SUMMARY_TOKENS + u64::from(reply));
        let (share, tokens) = (policy.share_percent, policy.tokens);
        let at = match policy.kind.as_str() {
            "off" => return Ok(None),
            "tokens" if tokens > 0 => tokens as u64,
            "auto" if window > 0 => window - reserve.min(window / 2),
            "share" if window > 0 && (1..=100).contains(&share) => {
                (window * share as u64).div_ceil(100)
            }
            _ => return Err(unmeasurable()),
        };
        Ok(Some(at))
    }
}

fn unmeasurable() -> Error {
    Error::UnsupportedControl(Box::new(UnsupportedControl {
        feature: FEATURE_COMPACTION_POLICY.into(),
        reason: CONTROL_UNSATISFIABLE,
        field: "compaction_policy".into(),
        ..UnsupportedControl::default()
    }))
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

fn output(value: &Value) -> Option<Output> {
    match value {
        Value::String(text) if text == "auto" => Some(Output::Auto),
        Value::String(text) if text == "max" => Some(Output::Max),
        value => tokens(value).map(Output::Tokens),
    }
}

fn window_on(asked: Option<u32>, ceiling: u32, own: u32) -> u32 {
    match asked {
        Some(asked) if ceiling == 0 || asked <= ceiling => asked,
        _ => own,
    }
}

fn ceiling(model: &Model) -> u32 {
    let row = Catalog::embedded().provider(&model.provider);
    let declared = row.and_then(|row| row.models.iter().find(|known| known.id == model.id));
    let raised = declared
        .map(|known| known.max_context_window)
        .filter(|window| *window > 0)
        .or(row.map(|row| row.max_context_window));
    let raised = raised.and_then(|window| u32::try_from(window).ok());
    raised.unwrap_or(0).max(model.context_window)
}

fn refused(detail: &'static str) -> Error {
    Error::InvalidSubmissionDetail(detail)
}

fn tokens(value: &Value) -> Option<u32> {
    let count = value.as_u64().filter(|count| *count > 0)?;
    u32::try_from(count).ok()
}
