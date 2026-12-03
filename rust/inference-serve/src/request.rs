use std::collections::BTreeMap;

use oxap_provider::{
    AssistantContent, ContentPart, Context, Message, StopReason, TextPart, Tool, ToolChoice,
    UserContent,
};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use serde_json::Value;

pub const CODE_INVALID_REQUEST: &str = "invalid_request";
pub const CODE_UNSUPPORTED_FEATURE: &str = "unsupported_feature";

const REFUSAL_TEXT_ONLY: &str = "this endpoint forwards text content only";
const REFUSAL_MISPLACED_PART: &str = "a reasoning or tool_call part belongs to an assistant message, a tool_result to a user or tool message, and a tool-role message must carry one";

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct CreateRequest {
    pub model_ref: String,
    pub messages: Vec<RequestMessage>,
    pub tools: Vec<RequestTool>,
    pub max_output_tokens: i64,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub stream: Option<bool>,
    pub include_snapshot: String,
    pub allow_degraded_features: Vec<String>,
    pub headers: BTreeMap<String, String>,
    pub output_schema: Option<Box<RawValue>>,
    pub reasoning: Option<Box<RawValue>>,
    pub tool_choice: Option<Box<RawValue>>,
    pub credential_ref: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct RequestMessage {
    pub role: String,
    #[serde(deserialize_with = "held")]
    pub content: Option<Box<RawValue>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct RequestTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRef {
    pub provider_id: String,
    pub wire: String,
    pub model_id: String,
}

#[derive(Debug)]
pub struct Prepared {
    pub tool_choice: Option<ToolChoice>,
    pub conversation: Context,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PartText {
    #[serde(rename = "type")]
    kind: String,
    text: String,
}

#[derive(Deserialize)]
struct NamedFunction {
    function: String,
}

fn held<'de, D: Deserializer<'de>>(raw: D) -> Result<Option<Box<RawValue>>, D::Error> {
    Box::<RawValue>::deserialize(raw).map(Some)
}

pub fn parse_model_ref(reference: &str) -> Option<ModelRef> {
    let (provider_id, rest) = reference.split_once('/')?;
    let (component, model_id) = rest.split_once('@')?;
    if provider_id.is_empty() || component.is_empty() || model_id.is_empty() {
        return None;
    }
    let wire = match component {
        "openai-chat-completions" => "openai-completions",
        "anthropic-messages" | "openai-responses" => component,
        "other:google-generative-ai" | "other:google-gemini-cli" => &component["other:".len()..],
        "other:ollama-chat" => "ollama",
        other => match other.strip_prefix("other:") {
            Some(id) if !id.is_empty() => other,
            _ => return None,
        },
    };
    Some(ModelRef {
        provider_id: provider_id.into(),
        wire: wire.into(),
        model_id: model_id.into(),
    })
}

type Refusal = (&'static str, String);

impl CreateRequest {
    pub fn prepare(&self) -> Result<Prepared, Refusal> {
        let unsupported = |reason: &str| (CODE_UNSUPPORTED_FEATURE, reason.to_owned());
        let tool_choice = tool_choice_of(self.tool_choice.as_deref()).ok_or_else(|| {
            (
                CODE_INVALID_REQUEST,
                "tool_choice must be auto, none, required or an object naming a function".into(),
            )
        })?;
        if let Some(reason) = self.unforwarded() {
            return Err(unsupported(reason));
        }
        if let Some(reason) = message_refusal(&self.messages) {
            return Err(unsupported(reason));
        }
        let conversation = self.conversation().map_err(|reason| unsupported(&reason))?;
        if self.output_schema.is_some() {
            return Err(unsupported(
                "this endpoint does not forward a structured output schema",
            ));
        }
        if self.reasoning.is_some() {
            return Err(unsupported(
                "this endpoint does not forward reasoning options yet",
            ));
        }
        Ok(Prepared {
            tool_choice,
            conversation,
        })
    }

    fn unforwarded(&self) -> Option<&'static str> {
        if !matches!(self.include_snapshot.as_str(), "" | "never")
            && !self
                .allow_degraded_features
                .iter()
                .any(|feature| feature == "inference.snapshot")
        {
            return Some("this endpoint does not serve snapshots yet");
        }
        if self.stream == Some(false) {
            return Some("this endpoint streams every inference and cannot answer unary");
        }
        if self.top_p.is_some() {
            return Some("this endpoint does not forward top_p");
        }
        if !self.headers.is_empty() {
            return Some("this endpoint does not forward request headers to a provider");
        }
        None
    }

    fn conversation(&self) -> Result<Context, String> {
        let mut conversation = Context::default();
        for message in &self.messages {
            let text = text_of(message.content.as_deref())?;
            match message.role.as_str() {
                "system" | "developer" => {
                    conversation.system_prompt = Some(match conversation.system_prompt.take() {
                        Some(joined) => format!("{joined}\n\n{text}"),
                        None => text,
                    })
                }
                "user" => conversation
                    .messages
                    .push(Message::User(UserContent::Text(text))),
                "assistant" => conversation
                    .messages
                    .push(Message::Assistant(AssistantContent {
                        parts: vec![ContentPart::Text(TextPart { text })],
                        stop_reason: StopReason::Stop,
                        api: String::new(),
                        provider: String::new(),
                        model: String::new(),
                    })),
                role => return Err(format!("this endpoint does not carry a {role} message yet")),
            }
        }
        conversation.tools = self
            .tools
            .iter()
            .map(|tool| Tool {
                name: tool.name.clone(),
                description: tool.description.clone(),
                parameters: tool.input_schema.clone(),
            })
            .collect();
        Ok(conversation)
    }
}

fn tool_choice_of(raw: Option<&RawValue>) -> Option<Option<ToolChoice>> {
    let Some(raw) = raw else {
        return Some(None);
    };
    if let Ok(mode) = serde_json::from_str::<String>(raw.get()) {
        return match mode.as_str() {
            "auto" => Some(Some(ToolChoice::Auto)),
            "none" => Some(Some(ToolChoice::None)),
            "required" => Some(Some(ToolChoice::Required)),
            _ => None,
        };
    }
    match serde_json::from_str::<NamedFunction>(raw.get()) {
        Ok(named) if !named.function.is_empty() => Some(Some(ToolChoice::Function(named.function))),
        _ => None,
    }
}

fn parts_of(content: Option<&RawValue>) -> Option<Vec<PartText>> {
    serde_json::from_str::<Option<Vec<PartText>>>(content?.get())
        .ok()
        .map(Option::unwrap_or_default)
}

fn message_refusal(messages: &[RequestMessage]) -> Option<&'static str> {
    for message in messages {
        let Some(parts) = parts_of(message.content.as_deref()) else {
            if message.role == "tool" {
                return Some(REFUSAL_MISPLACED_PART);
            }
            continue;
        };
        if parts.iter().any(|part| part.kind == "image") {
            return Some(REFUSAL_TEXT_ONLY);
        }
        let mut carries_result = false;
        for part in &parts {
            match part.kind.as_str() {
                "reasoning" | "tool_call" if message.role != "assistant" => {
                    return Some(REFUSAL_MISPLACED_PART)
                }
                "tool_result" if message.role != "user" && message.role != "tool" => {
                    return Some(REFUSAL_MISPLACED_PART)
                }
                "tool_result" => carries_result = true,
                _ => {}
            }
        }
        if message.role == "tool" && !carries_result {
            return Some(REFUSAL_MISPLACED_PART);
        }
    }
    None
}

fn text_of(content: Option<&RawValue>) -> Result<String, String> {
    if let Some(Ok(text)) = content.map(|raw| serde_json::from_str::<Option<String>>(raw.get())) {
        return Ok(text.unwrap_or_default());
    }
    let parts = parts_of(content)
        .ok_or_else(|| "this endpoint carries only text content yet".to_owned())?;
    let mut joined = String::new();
    for part in parts {
        if part.kind != "text" {
            return Err(format!(
                "this endpoint does not carry a {} part yet",
                part.kind
            ));
        }
        joined.push_str(&part.text);
    }
    Ok(joined)
}
