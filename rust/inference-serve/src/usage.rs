use crate::envelope::CODE_PROVIDER_UNAVAILABLE;
use serde::Serialize;

pub const CODE_CREDENTIAL_REJECTED: &str = "credential_rejected";
pub const CODE_RATE_LIMITED: &str = "rate_limited";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub input_tokens: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub cache_read_input_tokens: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub cache_write_input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

impl From<&oxap_provider::Usage> for Usage {
    fn from(usage: &oxap_provider::Usage) -> Self {
        let summed = usage
            .input_tokens
            .saturating_add(usage.cache_read_tokens)
            .saturating_add(usage.cache_write_tokens)
            .saturating_add(usage.output_tokens);
        Usage {
            input_tokens: usage.input_tokens,
            cache_read_input_tokens: usage.cache_read_tokens,
            cache_write_input_tokens: usage.cache_write_tokens,
            output_tokens: usage.output_tokens,
            total_tokens: if usage.total_tokens == 0 {
                summed
            } else {
                usage.total_tokens
            },
        }
    }
}

pub fn failure_code(message: &str) -> &'static str {
    const MARKER: &str = "request failed: HTTP ";
    let Some(start) = message.find(MARKER) else {
        return CODE_PROVIDER_UNAVAILABLE;
    };
    let digits = &message[start + MARKER.len()..];
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    match digits[..end].parse::<u32>() {
        Ok(401 | 403) => CODE_CREDENTIAL_REJECTED,
        Ok(429) => CODE_RATE_LIMITED,
        _ => CODE_PROVIDER_UNAVAILABLE,
    }
}
