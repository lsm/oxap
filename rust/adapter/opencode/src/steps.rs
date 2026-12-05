use oxap_adapter::gojson::{structure, zero};
use oxap_protocol::{Envelope, Usage};
use serde::{de::IgnoredAny, Deserialize, Deserializer};
use serde_json::json;

use crate::events::RunOutput;
use crate::native::{
    decode_data, Error, Event, SessionError, TokenAccounting, TYPE_STEP_ENDED, TYPE_STEP_FAILED,
};

const COST_EXTENSION: &str = "io.github.anomalyco.opencode.cost";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    #[serde(rename = "sessionID")]
    _session_id: String,
    #[serde(default, rename = "assistantMessageID", deserialize_with = "zero")]
    _message_id: String,
    #[serde(default, deserialize_with = "zero")]
    finish: String,
    #[serde(default, rename = "rawFinish", deserialize_with = "zero")]
    _raw_finish: String,
    #[serde(default, rename = "providerState")]
    _provider_state: Option<IgnoredAny>,
    #[serde(default, rename = "native")]
    _native: Option<IgnoredAny>,
    #[serde(default, rename = "snapshot", deserialize_with = "zero")]
    _snapshot: String,
    #[serde(default, rename = "files")]
    _files: Option<Vec<String>>,
    #[serde(default, deserialize_with = "zero")]
    cost: f64,
    #[serde(default, deserialize_with = "structure")]
    tokens: TokenAccounting,
    #[serde(default, rename = "retryAfterMs", deserialize_with = "present")]
    retry_after_ms: Option<Option<i64>>,
    #[serde(default, deserialize_with = "present")]
    error: Option<Option<SessionError>>,
}

fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

pub(crate) struct StepFailure {
    pub(crate) message: String,
    pub(crate) retry_after_ms: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Steps {
    cost: f64,
    pub(crate) failure: Option<StepFailure>,
}

impl Steps {
    pub(crate) fn observe(&mut self, event: &Event, output: &mut RunOutput) -> Result<(), Error> {
        if !matches!(event.kind.as_str(), TYPE_STEP_ENDED | TYPE_STEP_FAILED) {
            return Ok(());
        }
        let step: Step = decode_data(event)?;
        if event.kind == TYPE_STEP_FAILED {
            let failure = step.error.flatten().unwrap_or_default();
            let direct = step.retry_after_ms.flatten();
            let nested = failure.retry_after_ms;
            if [direct, nested]
                .into_iter()
                .flatten()
                .any(|delay| delay < 0)
            {
                return Err(Error::InvalidWire(
                    "retryAfterMs must be non-negative".into(),
                ));
            }
            self.failure = Some(StepFailure {
                message: failure.message,
                retry_after_ms: direct.or(nested).map(|delay| delay as u64),
            });
        } else {
            if step.error.is_some() || step.retry_after_ms.is_some() {
                return Err(Error::InvalidWire(
                    "step.ended cannot include an error or retry delay".into(),
                ));
            }
            output.stop_reason = if step.finish.is_empty() {
                "unknown".into()
            } else {
                step.finish
            };
            add_usage(output.usage.get_or_insert_with(Usage::default), step.tokens)?;
        }
        self.cost += step.cost;
        Ok(())
    }

    pub(crate) fn attach_cost(&self, envelope: &mut Envelope) {
        if self.cost.is_finite() {
            if let Ok(value) =
                serde_json::value::to_raw_value(&json!({"total_cost_usd": self.cost}))
            {
                envelope.extensions.insert(COST_EXTENSION.into(), value);
            }
        }
    }
}

fn add_usage(usage: &mut Usage, tokens: TokenAccounting) -> Result<(), Error> {
    let native = [
        tokens.input,
        tokens.output,
        tokens.reasoning,
        tokens.cache.read,
        tokens.cache.write,
    ];
    if native.iter().any(|&count| count < 0.0) {
        return Err(Error::InvalidWire(
            "OpenCode reported a negative token count".into(),
        ));
    }
    let [input, output, reasoning, read, write] = native.map(|count| count as u64);
    let output = output.wrapping_add(reasoning);
    let total = input
        .wrapping_add(output)
        .wrapping_add(read)
        .wrapping_add(write);
    for (count, increment) in [
        (&mut usage.input_tokens, input),
        (&mut usage.output_tokens, output),
        (&mut usage.total_tokens, total),
        (&mut usage.reasoning_tokens, reasoning),
        (&mut usage.cache_read_input_tokens, read),
        (&mut usage.cache_write_input_tokens, write),
    ] {
        *count = Some(count.unwrap_or_default().wrapping_add(increment));
    }
    Ok(())
}
