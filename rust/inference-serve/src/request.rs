use std::collections::BTreeMap;

use oxap_provider::{
    AssistantContent, ContentPart, Context, ImagePart, Message, StopReason, TextPart, Tool,
    ToolCall, ToolChoice, ToolResult, UserContent,
};
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use serde_json::Value;

pub const CODE_INVALID_REQUEST: &str = "invalid_request";
pub const CODE_UNSUPPORTED_FEATURE: &str = "unsupported_feature";

const REFUSAL_IMAGE: &str = "this endpoint forwards only inline images in user or tool messages";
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

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Part {
    Text {
        text: String,
    },
    Image {
        image: InlineImage,
    },
    ToolCall {
        tool_call_id: String,
        name: String,
        arguments_json: Value,
        carry: Option<String>,
    },
    ToolResult(ResultPart),
    Reasoning,
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResultPart {
    tool_call_id: String,
    result: Value,
    #[serde(default)]
    is_error: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct InlineImage {
    url: Option<String>,
    data: String,
    media_type: String,
}

impl InlineImage {
    fn supported(&self) -> bool {
        self.url.is_none() && !self.data.is_empty() && !self.media_type.is_empty()
    }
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
        let mut tool_names = BTreeMap::new();
        for message in &self.messages {
            let role = message.role.as_str();
            let parts = parts_of(message.content.as_deref())?;
            check_placement(role, &parts)?;
            let mut content = Vec::new();
            let mut text = String::new();
            let mut has_result = false;
            for part in parts {
                match part {
                    Part::Text { text: value } => {
                        text.push_str(&value);
                        content.push(ContentPart::Text(TextPart { text: value }));
                    }
                    Part::Image { image } => content.push(ContentPart::Image(ImagePart {
                        data: image.data,
                        media_type: image.media_type,
                    })),
                    Part::ToolCall { carry: Some(_), .. } => {
                        return Err("this provider does not round-trip a carry; see round_trips_carry on its descriptor".into());
                    }
                    Part::ToolCall {
                        tool_call_id,
                        name,
                        arguments_json,
                        carry: None,
                    } => {
                        tool_names.insert(tool_call_id.clone(), name.clone());
                        content.push(ContentPart::ToolCall(ToolCall {
                            id: tool_call_id,
                            name,
                            arguments: json_text(arguments_json),
                            thought_signature: None,
                        }));
                    }
                    Part::ToolResult(ResultPart {
                        tool_call_id,
                        result,
                        is_error,
                    }) => {
                        let tool_name = tool_names.get(&tool_call_id).cloned().unwrap_or_default();
                        conversation.messages.push(Message::ToolResult(ToolResult {
                            tool_call_id,
                            tool_name,
                            parts: vec![ContentPart::Text(TextPart {
                                text: json_text(result),
                            })],
                            is_error,
                            ..ToolResult::default()
                        }));
                        has_result = true;
                    }
                    Part::Reasoning => {
                        return Err("this endpoint does not carry a reasoning part yet".into())
                    }
                    Part::Unknown => {
                        return Err("this endpoint does not carry this content part".into())
                    }
                }
            }
            match role {
                "system" | "developer" => {
                    conversation.system_prompt = Some(match conversation.system_prompt.take() {
                        Some(joined) => format!("{joined}\n\n{text}"),
                        None => text,
                    })
                }
                "user" | "tool" => {
                    if content
                        .iter()
                        .any(|part| matches!(part, ContentPart::Image(_)))
                    {
                        conversation
                            .messages
                            .push(Message::User(UserContent::Parts(content)));
                    } else if !has_result || !text.is_empty() {
                        conversation
                            .messages
                            .push(Message::User(UserContent::Text(text)));
                    }
                }
                "assistant" => conversation
                    .messages
                    .push(Message::Assistant(AssistantContent {
                        parts: content,
                        stop_reason: StopReason::Stop,
                        api: String::new(),
                        provider: String::new(),
                        model: String::new(),
                    })),
                _ => return Err(format!("this endpoint does not carry a {role} message yet")),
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

fn parts_of(content: Option<&RawValue>) -> Result<Vec<Part>, String> {
    let raw = content.map_or("", RawValue::get);
    if let Ok(text) = serde_json::from_str::<Option<String>>(raw) {
        return Ok(vec![Part::Text {
            text: text.unwrap_or_default(),
        }]);
    }
    serde_json::from_str(raw).map_err(|_| "this endpoint cannot read the message content".into())
}

fn check_placement(role: &str, parts: &[Part]) -> Result<(), String> {
    let user_input = matches!(role, "user" | "tool");
    if parts
        .iter()
        .any(|part| matches!(part, Part::Image { image } if !user_input || !image.supported()))
    {
        return Err(REFUSAL_IMAGE.into());
    }
    let mut carries_result = false;
    for part in parts {
        match part {
            Part::Reasoning | Part::ToolCall { .. } if role != "assistant" => {
                return Err(REFUSAL_MISPLACED_PART.into());
            }
            Part::ToolResult(_) if !user_input => return Err(REFUSAL_MISPLACED_PART.into()),
            Part::ToolResult(_) => carries_result = true,
            _ => {}
        }
    }
    if role == "tool" && !carries_result {
        return Err(REFUSAL_MISPLACED_PART.into());
    }
    Ok(())
}

fn json_text(value: Value) -> String {
    match value {
        Value::String(text) => text,
        value => value.to_string(),
    }
}
