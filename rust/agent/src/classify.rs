use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorClass {
    Fatal,
    Transient,
    Throttled,
    ContextOverflow,
}

static HTTP_STATUS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"HTTP ([0-9]+)").unwrap());

static STATUS_WITHOUT_BODY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(400|413).*\(no body\)").unwrap());

const OVERFLOW_TEXTS: &[&str] = &[
    "prompt is too long",
    "input is too long for requested model",
    "exceeds the context window",
    "maximum prompt length is",
    "reduce the length of the messages",
    "maximum context length is",
    "exceeds the limit of",
    "exceeds the available context size",
    "greater than the context length",
    "context window exceeds limit",
    "exceeded model token limit",
    "context_length_exceeded",
    "context length exceeded",
    "too many tokens",
    "token limit exceeded",
];

const THROTTLED_TEXTS: &[&str] = &[
    "rate limit",
    "ratelimit",
    "too many requests",
    "resource exhausted",
];

const TRANSIENT_TEXTS: &[&str] = &[
    "overloaded",
    "service unavailable",
    "temporarily unavailable",
    "try again",
    "retry later",
    "other side closed",
    "read error",
    "read failed",
    "receive failed",
    "timed out",
    "connection reset",
    "unexpected eof",
];

pub fn classify(reason: &str) -> ErrorClass {
    let text = reason.to_lowercase();
    if contains_any(&text, OVERFLOW_TEXTS)
        || STATUS_WITHOUT_BODY.is_match(&text)
        || text.contains("input token count") && text.contains("exceeds the maximum")
    {
        return ErrorClass::ContextOverflow;
    }
    if let Some(status) = HTTP_STATUS.captures(reason) {
        return match status[1].parse::<u64>() {
            Ok(429) => ErrorClass::Throttled,
            Ok(500 | 502 | 503 | 504) => ErrorClass::Transient,
            _ => ErrorClass::Fatal,
        };
    }
    if contains_any(&text, THROTTLED_TEXTS) {
        return ErrorClass::Throttled;
    }
    if contains_any(&text, TRANSIENT_TEXTS) {
        return ErrorClass::Transient;
    }
    ErrorClass::Fatal
}

pub fn retryable(reason: &str) -> bool {
    matches!(
        classify(reason),
        ErrorClass::Transient | ErrorClass::Throttled
    )
}

fn contains_any(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}
