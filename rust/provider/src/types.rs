use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::azure::AZURE_OPENAI_RESPONSES_API;
use crate::responses::{OPENAI_CODEX_RESPONSES_API, OPENAI_RESPONSES_API};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    System,
    Developer,
    User,
    Assistant,
    Tool,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::System => "system",
            Role::Developer => "developer",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    Stop,
    Length,
    ToolUse,
    ContentFilter,
    Aborted,
    Error,
}

impl StopReason {
    pub fn as_str(self) -> &'static str {
        match self {
            StopReason::Stop => "stop",
            StopReason::Length => "length",
            StopReason::ToolUse => "tool_use",
            StopReason::ContentFilter => "content_filter",
            StopReason::Aborted => "aborted",
            StopReason::Error => "error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolChoice {
    Auto,
    None,
    Required,
    Function(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextPart {
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImagePart {
    pub data: String,
    pub media_type: String,
}

impl ImagePart {
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.media_type, self.data)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThinkingPart {
    pub thinking: String,
    pub signature: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
    pub thought_signature: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContentPart {
    Text(TextPart),
    Image(ImagePart),
    Thinking(ThinkingPart),
    ToolCall(ToolCall),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserContent {
    Text(String),
    Parts(Vec<ContentPart>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssistantContent {
    pub parts: Vec<ContentPart>,
    pub stop_reason: StopReason,
    pub api: String,
    pub provider: String,
    pub model: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolResult {
    pub tool_call_id: String,
    pub tool_name: String,
    pub parts: Vec<ContentPart>,
    pub is_error: bool,
    pub details: Option<Value>,
    pub artifacts: Vec<ArtifactReference>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactReference {
    pub artifact_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub byte_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    User(UserContent),
    Assistant(AssistantContent),
    ToolResult(ToolResult),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    pub messages: Vec<Message>,
    pub system_prompt: Option<String>,
    pub tools: Vec<Tool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamOptions {
    pub ping_millis: i64,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f64>,
    pub reasoning_effort: Option<String>,
    pub tool_choice: Option<ToolChoice>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    pub total: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost: Cost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThinkingFormat {
    OpenAi,
    Zai,
    Qwen,
}

impl ThinkingFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            ThinkingFormat::OpenAi => "openai",
            ThinkingFormat::Zai => "zai",
            ThinkingFormat::Qwen => "qwen",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CompatOptions {
    pub supports_store: Option<bool>,
    pub supports_developer_role: Option<bool>,
    pub supports_reasoning_effort: Option<bool>,
    pub supports_usage_in_streaming: Option<bool>,
    pub max_tokens_field: Option<String>,
    pub requires_tool_result_name: Option<bool>,
    pub requires_assistant_after_tool_result: Option<bool>,
    pub requires_thinking_as_text: Option<bool>,
    pub requires_mistral_tool_ids: Option<bool>,
    pub thinking_format: Option<ThinkingFormat>,
    pub supports_strict_mode: Option<bool>,
    pub supports_anthropic_cache_ttl: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub api: String,
    pub provider: String,
    pub base_url: Option<String>,
    pub compat: Option<CompatOptions>,
    pub allows_anonymous: bool,
    pub reasoning: bool,
    pub context_window: u32,
    pub max_tokens: u32,
    pub cost: Cost,
}

impl Model {
    pub fn wire(&self) -> Option<&'static str> {
        match self.api.as_str() {
            "openai-completions" => Some("openai-chat-completions"),
            "anthropic-messages" => Some("anthropic-messages"),
            OPENAI_RESPONSES_API | AZURE_OPENAI_RESPONSES_API | OPENAI_CODEX_RESPONSES_API => {
                Some(OPENAI_RESPONSES_API)
            }
            "google-generative-ai" => Some("other:google-generative-ai"),
            "google-gemini-cli" => Some("other:google-gemini-cli"),
            "ollama" => Some("other:ollama-chat"),
            _ => None,
        }
    }
}
