use serde::Deserialize;
use serde_json::{value::RawValue, Value};

use crate::content;
use crate::lifecycle::LifecycleNotice;
use crate::native::{decode_strict, Members, EVENT_MESSAGE_END};
use crate::tools::{is_tool_event, RunTools};

#[derive(Debug)]
pub struct FinalMessage {
    pub content: Box<RawValue>,
    pub stop_reason: String,
}

#[derive(Clone, Copy, Debug)]
pub enum OpenTools {
    Cancel,
    Fail,
}

#[derive(Debug)]
pub enum Settlement {
    Completed(FinalMessage),
    Cancelled,
    Failed {
        code: &'static str,
        message: String,
        open_tools: OpenTools,
    },
}

#[derive(Default)]
pub struct RunSettlement {
    fallback: Option<Assistant>,
    pub(crate) tools: RunTools,
    terminal: bool,
}

#[derive(Deserialize)]
struct MessageEnd {
    message: Box<RawValue>,
}

struct Assistant {
    content: Box<RawValue>,
    stop_reason: String,
    error_message: String,
}

impl RunSettlement {
    pub fn observe(&mut self, notice: LifecycleNotice, cancel_intent: bool) -> Option<Settlement> {
        let outcome = self.observe_candidate(notice, cancel_intent)?;
        if let Settlement::Completed(message) = &outcome {
            if let Err(error) = decode_strict(message.content.get())
                .and_then(|content| self.tools.check_references(&content))
            {
                return Some(failed("pi_invalid_final_message", error, OpenTools::Fail));
            }
        }
        Some(outcome)
    }

    pub(crate) fn observe_candidate(
        &mut self,
        notice: LifecycleNotice,
        cancel_intent: bool,
    ) -> Option<Settlement> {
        if self.terminal {
            return None;
        }
        let outcome = match notice {
            LifecycleNotice::Event(event) if event.kind == EVENT_MESSAGE_END => {
                match decode_strict::<MessageEnd>(&event.raw)
                    .and_then(|end| assistant(&end.message))
                {
                    Ok(Some(message)) => {
                        self.fallback = Some(message);
                        return None;
                    }
                    Ok(None) => return None,
                    Err(error) => failed("pi_invalid_message_end", error, OpenTools::Cancel),
                }
            }
            LifecycleNotice::Event(event) if is_tool_event(&event.kind) => {
                match self.tools.observe(&event) {
                    Ok(_) => return None,
                    Err((code, message)) => failed(code, message, OpenTools::Cancel),
                }
            }
            LifecycleNotice::Retrying => {
                self.fallback = None;
                return None;
            }
            LifecycleNotice::Settled(candidate) => {
                settle(candidate, self.fallback.take(), cancel_intent)
            }
            LifecycleNotice::Failed { code, message } => failed(code, message, OpenTools::Cancel),
            _ => return None,
        };
        self.terminal = true;
        Some(outcome)
    }
}

fn settle(
    candidate: Option<Vec<Box<RawValue>>>,
    fallback: Option<Assistant>,
    cancel_intent: bool,
) -> Settlement {
    let Some(candidate) = candidate else {
        return match cancel_intent {
            true => Settlement::Cancelled,
            false => failed(
                "pi_missing_agent_end",
                "terminal agent_end is missing",
                OpenTools::Fail,
            ),
        };
    };
    let message = candidate
        .iter()
        .rev()
        .find_map(|message| assistant(message).transpose());
    let message = match message.transpose() {
        Ok(message) => message.or(fallback),
        Err(error) => return failed("pi_invalid_final_message", error, OpenTools::Cancel),
    };
    let Some(mut message) = message else {
        return failed(
            "pi_missing_final_message",
            "settlement omitted assistant message",
            OpenTools::Fail,
        );
    };
    if cancel_intent && message.stop_reason == "aborted" {
        return Settlement::Cancelled;
    }
    if !message.error_message.is_empty()
        || matches!(message.stop_reason.as_str(), "error" | "aborted")
    {
        if message.error_message.is_empty() {
            message.error_message = "Pi agent failed".into();
        }
        return failed("pi_agent_failed", message.error_message, OpenTools::Fail);
    }
    if message.stop_reason.is_empty() {
        message.stop_reason = "end_turn".into();
    }
    Settlement::Completed(FinalMessage {
        content: message.content,
        stop_reason: message.stop_reason,
    })
}

fn failed(code: &'static str, message: impl Into<String>, open_tools: OpenTools) -> Settlement {
    Settlement::Failed {
        code,
        message: message.into(),
        open_tools,
    }
}

const ASSISTANT: &str = concat!(
    "api provider model usage stopReason responseModel responseId providerThinkingLevel ",
    "thinkingLevel errorMessage rawStopReason diagnostics endTurn deferred durationMs"
);
const TOOL: &str =
    "toolCallId toolName isError addedToolNames details usage nestedCalls durationMs";
const SYSTEM: &str = "sections toolsAdded toolsRemoved";

fn text_or_null(value: &Value) -> bool {
    value.is_string() || value.is_null()
}

fn member_type(key: &str, value: &Value) -> bool {
    const TEXT_FIELDS: &str = concat!(
        "api provider model stopReason responseModel responseId providerThinkingLevel ",
        "thinkingLevel errorMessage rawStopReason toolCallId toolName"
    );
    if value.is_null() {
        return true;
    }
    if TEXT_FIELDS
        .split_ascii_whitespace()
        .any(|field| field == key)
    {
        return value.is_string();
    }
    match key {
        "timestamp" => value.is_i64(),
        "durationMs" => value.is_number(),
        "endTurn" | "isError" => value.is_boolean(),
        "diagnostics" | "toolsAdded" | "toolsRemoved" => value.is_array(),
        "addedToolNames" => value
            .as_array()
            .is_some_and(|items| items.iter().all(text_or_null)),
        "sections" => value
            .as_object()
            .is_some_and(|items| items.values().all(text_or_null)),
        _ => true,
    }
}

fn assistant(raw: &RawValue) -> Result<Option<Assistant>, String> {
    let Members(members) = decode_strict(raw.get())?;
    let has = |key| members.iter().any(|(name, _)| name == key);
    let role: String = members
        .iter()
        .find(|(name, _)| name == "role")
        .and_then(|(_, raw)| serde_json::from_str(raw.get()).ok())
        .ok_or("message requires role")?;
    let (required, fields): (&[&str], &str) = match role.as_str() {
        "assistant" => (
            &["api", "provider", "model", "usage", "stopReason"],
            ASSISTANT,
        ),
        "toolResult" => (&["toolCallId", "toolName", "isError"], TOOL),
        "user" => (&[], ""),
        "system" => (&[], SYSTEM),
        _ => return Err(format!("unknown message role {role:?}")),
    };
    for key in ["content", "timestamp"]
        .into_iter()
        .chain(required.iter().copied())
    {
        if !has(key) {
            return Err(format!("{role} message requires {key}"));
        }
    }
    let mut content = None;
    let mut stop_reason = String::new();
    let mut error_message = String::new();
    for (name, raw) in members {
        let key = ["role", "content", "timestamp"]
            .into_iter()
            .chain(fields.split_ascii_whitespace())
            .find(|key| name.eq_ignore_ascii_case(key))
            .ok_or_else(|| format!("unknown {role} message member {name:?}"))?;
        let value: Value = serde_json::from_str(raw.get()).map_err(|error| error.to_string())?;
        if !member_type(key, &value) {
            return Err(format!("invalid {role} message member {name:?}"));
        }
        match key {
            "content" if name == "content" => {
                content::validate(&role, &value)?;
                content = Some(raw);
            }
            "stopReason" => stop_reason = value.as_str().unwrap_or_default().into(),
            "errorMessage" => error_message = value.as_str().unwrap_or_default().into(),
            _ => {}
        }
    }
    Ok(content
        .filter(|_| role == "assistant")
        .map(|content| Assistant {
            content,
            stop_reason,
            error_message,
        }))
}
