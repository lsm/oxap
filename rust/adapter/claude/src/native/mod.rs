mod decode;
pub(crate) mod source;
mod write;

use oxap_adapter::gojson::{strings, zero};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use source::{raw, slice, structure, structures};

pub use decode::{
    decode_control_request, decode_observation, ControlRequest, Invalid, Observation,
};
pub use write::{
    apply_flag_settings_request, decode_interrupt_result, decode_settings, deny_tool,
    get_settings_request, hook_continue, initialize_request, interrupt_request, mcp_response,
    new_user_turn, permission_allow, permission_deny, settings_flags, validate_turn_uuid,
    AppliedSettings, EffectiveSettings, FlagSettings, InterruptResult, Settings,
};

pub type Raw = Option<Box<RawValue>>;

pub const TYPE_USER: &str = "user";
pub const TYPE_ASSISTANT: &str = "assistant";
pub const TYPE_SYSTEM: &str = "system";
pub const TYPE_RESULT: &str = "result";
pub const TYPE_STREAM_EVENT: &str = "stream_event";
pub const TYPE_TOOL_PROGRESS: &str = "tool_progress";
pub const TYPE_COMMAND_LIFECYCLE: &str = "command_lifecycle";
pub const TYPE_KEEP_ALIVE: &str = "keep_alive";
pub const TYPE_CONVERSATION: &str = "conversation_reset";
pub const TYPE_RATE_LIMIT: &str = "rate_limit_event";

pub const SYSTEM_INIT: &str = "init";
pub const SYSTEM_STATUS: &str = "status";
pub const SYSTEM_SESSION_STATE: &str = "session_state_changed";
pub const SYSTEM_TASK_STARTED: &str = "task_started";
pub const SYSTEM_TASK_PROGRESS: &str = "task_progress";
pub const SYSTEM_TASK_NOTIFICATION: &str = "task_notification";
pub const SYSTEM_TASK_UPDATED: &str = "task_updated";
pub const SYSTEM_PERMISSION_DENIED: &str = "permission_denied";
pub const SYSTEM_INFORMATIONAL: &str = "informational";
pub const SYSTEM_COMPACT_BOUNDARY: &str = "compact_boundary";
pub const SYSTEM_BACKGROUND_CHANGED: &str = "background_tasks_changed";

pub const RESULT_SUCCESS: &str = "success";
pub const RESULT_ERROR_DURING_EXECUTION: &str = "error_during_execution";
pub const RESULT_ERROR_MAX_TURNS: &str = "error_max_turns";
pub const RESULT_ERROR_MAX_BUDGET_USD: &str = "error_max_budget_usd";
pub const RESULT_ERROR_STRUCTURED_OUTPUT: &str = "error_max_structured_output_retries";

pub const TERMINAL_ABORTED_STREAMING: &str = "aborted_streaming";
pub const TERMINAL_ABORTED_TOOLS: &str = "aborted_tools";
pub const TERMINAL_COMPLETED: &str = "completed";
pub const TERMINAL_MAX_TURNS: &str = "max_turns";

pub const COMMAND_QUEUED: &str = "queued";
pub const COMMAND_STARTED: &str = "started";
pub const COMMAND_COMPLETED: &str = "completed";
pub const COMMAND_CANCELLED: &str = "cancelled";

pub const CONTROL_INITIALIZE: &str = "initialize";
pub const CONTROL_APPLY_FLAGS: &str = "apply_flag_settings";
pub const CONTROL_INTERRUPT: &str = "interrupt";
pub const CONTROL_CAN_USE_TOOL: &str = "can_use_tool";
pub const CONTROL_HOOK_CALLBACK: &str = "hook_callback";
pub const CONTROL_MCP_MESSAGE: &str = "mcp_message";

pub const HOOK_PRE_TOOL_USE: &str = "PreToolUse";
pub const TOOL_SELECTION_HOOK: &str = "oxap_tool_selection";

pub const STATUS_COMPACTING: &str = "compacting";
pub const COMPACT_RESULT_SUCCESS: &str = "success";
pub const COMPACT_RESULT_FAILED: &str = "failed";

pub fn terminal_task_status(status: &str) -> bool {
    matches!(status, "completed" | "failed" | "stopped" | "killed")
}

fn empty(value: &Raw) -> bool {
    value.is_none()
}

fn optional_blocks<'de, D>(deserializer: D) -> Result<Option<Vec<ContentBlock>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = <&'de RawValue>::deserialize(deserializer)?;
    if value.get() == "null" {
        return Ok(None);
    }
    slice(value).map(Some).map_err(serde::de::Error::custom)
}

fn optional_strings<'de, D>(deserializer: D) -> Result<Option<Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let items = Option::<Vec<Option<String>>>::deserialize(deserializer)?;
    Ok(items.map(|items| items.into_iter().map(Option::unwrap_or_default).collect()))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    #[serde(default, deserialize_with = "zero")]
    pub kind: String,
    #[serde(
        default,
        deserialize_with = "zero",
        skip_serializing_if = "String::is_empty"
    )]
    pub from: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ContentBlock {
    #[serde(default, rename = "type", deserialize_with = "zero")]
    pub kind: String,
    #[serde(
        default,
        deserialize_with = "zero",
        skip_serializing_if = "String::is_empty"
    )]
    pub text: String,
    #[serde(
        default,
        deserialize_with = "zero",
        skip_serializing_if = "String::is_empty"
    )]
    pub thinking: String,
    #[serde(
        default,
        deserialize_with = "zero",
        skip_serializing_if = "String::is_empty"
    )]
    pub id: String,
    #[serde(
        default,
        deserialize_with = "zero",
        skip_serializing_if = "String::is_empty"
    )]
    pub name: String,
    #[serde(default, deserialize_with = "raw", skip_serializing_if = "empty")]
    pub input: Raw,
    #[serde(
        default,
        deserialize_with = "zero",
        skip_serializing_if = "String::is_empty"
    )]
    pub tool_use_id: String,
    #[serde(default, deserialize_with = "raw", skip_serializing_if = "empty")]
    pub content: Raw,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct UserMessage {
    #[serde(default, deserialize_with = "zero")]
    pub role: String,
    #[serde(default, deserialize_with = "raw")]
    pub content: Raw,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct UserFrame {
    #[serde(default, deserialize_with = "structure")]
    pub message: UserMessage,
    #[serde(default)]
    pub parent_tool_use_id: Option<String>,
    #[serde(default, deserialize_with = "raw")]
    pub tool_use_result: Raw,
    #[serde(default)]
    pub origin: Option<Origin>,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
}

impl UserFrame {
    pub fn blocks(&self) -> Option<Vec<ContentBlock>> {
        source::decode_slice(self.message.content.as_deref()?.get()).ok()
    }

    pub fn text_content(&self) -> Option<String> {
        let raw = self.message.content.as_deref()?;
        source::decode::<Option<String>>(raw.get())
            .ok()
            .map(Option::unwrap_or_default)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct AssistantMessage {
    #[serde(default, deserialize_with = "zero")]
    pub id: String,
    #[serde(default, deserialize_with = "zero")]
    pub model: String,
    #[serde(default, deserialize_with = "optional_blocks")]
    pub content: Option<Vec<ContentBlock>>,
    #[serde(default)]
    pub stop_reason: Option<String>,
    #[serde(default, deserialize_with = "raw")]
    pub usage: Raw,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct AssistantFrame {
    #[serde(default, deserialize_with = "structure")]
    pub message: AssistantMessage,
    #[serde(default)]
    pub parent_tool_use_id: Option<String>,
    #[serde(default, deserialize_with = "zero")]
    pub error: String,
    #[serde(default, deserialize_with = "zero")]
    pub user_message_uuid: String,
    #[serde(default, deserialize_with = "strings")]
    pub user_message_uuids: Vec<String>,
    #[serde(default, deserialize_with = "zero")]
    pub is_api_error_message: bool,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub input_tokens: Option<i64>,
    #[serde(default)]
    pub output_tokens: Option<i64>,
    #[serde(default)]
    pub cache_read_input_tokens: Option<i64>,
    #[serde(default)]
    pub cache_creation_input_tokens: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ResultFrame {
    #[serde(default, deserialize_with = "zero")]
    pub subtype: String,
    #[serde(default, deserialize_with = "zero")]
    pub duration_ms: i64,
    #[serde(default, deserialize_with = "zero")]
    pub duration_api_ms: i64,
    #[serde(default, deserialize_with = "zero")]
    pub is_error: bool,
    #[serde(default)]
    pub num_turns: Option<i64>,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
    #[serde(default)]
    pub stop_reason: Option<String>,
    #[serde(default)]
    pub total_cost_usd: Option<f64>,
    #[serde(default, deserialize_with = "raw")]
    pub structured_output: Raw,
    #[serde(default, deserialize_with = "structure")]
    pub usage: Usage,
    #[serde(default, rename = "modelUsage", deserialize_with = "raw")]
    pub model_usage: Raw,
    #[serde(default, deserialize_with = "raw")]
    pub permission_denials: Raw,
    #[serde(default)]
    pub queued_turn_count: Option<i64>,
    #[serde(default, deserialize_with = "strings")]
    pub errors: Vec<String>,
    #[serde(default)]
    pub api_error_status: Option<i64>,
    #[serde(default, deserialize_with = "zero")]
    pub user_message_uuid: String,
    #[serde(default, deserialize_with = "strings")]
    pub user_message_uuids: Vec<String>,
    #[serde(default, deserialize_with = "zero")]
    pub terminal_reason: String,
    #[serde(default, deserialize_with = "zero")]
    pub result: String,
    #[serde(default)]
    pub origin: Option<Origin>,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
}

impl ResultFrame {
    pub fn cancelled(&self) -> bool {
        matches!(
            self.terminal_reason.as_str(),
            TERMINAL_ABORTED_STREAMING | TERMINAL_ABORTED_TOOLS
        )
    }

    pub fn max_turns(&self) -> bool {
        self.subtype == RESULT_ERROR_MAX_TURNS || self.terminal_reason == TERMINAL_MAX_TURNS
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct StreamEventFrame {
    #[serde(default, deserialize_with = "raw")]
    pub event: Raw,
    #[serde(default)]
    pub parent_tool_use_id: Option<String>,
    #[serde(default, deserialize_with = "zero")]
    pub user_message_uuid: String,
    #[serde(default, deserialize_with = "strings")]
    pub user_message_uuids: Vec<String>,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Default, Deserialize)]
struct StreamDelta {
    #[serde(default, rename = "type", deserialize_with = "zero")]
    kind: String,
    #[serde(default, deserialize_with = "zero")]
    text: String,
    #[serde(default, deserialize_with = "zero")]
    thinking: String,
}

#[derive(Default, Deserialize)]
struct StreamEvent {
    #[serde(default, rename = "type", deserialize_with = "zero")]
    kind: String,
    #[serde(default, deserialize_with = "structure")]
    delta: StreamDelta,
}

impl StreamEventFrame {
    pub fn stream_delta(&self) -> Option<(&'static str, String)> {
        let event: StreamEvent = source::decode(self.event.as_deref()?.get()).ok()?;
        if event.kind != "content_block_delta" {
            return None;
        }
        match event.delta.kind.as_str() {
            "text_delta" => Some(("text", event.delta.text)),
            "thinking_delta" => Some(("thinking", event.delta.thinking)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct CommandLifecycleFrame {
    #[serde(default, deserialize_with = "zero")]
    pub command_uuid: String,
    #[serde(default, deserialize_with = "zero")]
    pub state: String,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ToolProgressFrame {
    #[serde(default, deserialize_with = "zero")]
    pub tool_use_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub tool_name: String,
    #[serde(default)]
    pub parent_tool_use_id: Option<String>,
    #[serde(default, deserialize_with = "zero")]
    pub elapsed_time_seconds: f64,
    #[serde(default, deserialize_with = "zero")]
    pub task_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ConversationResetFrame {
    #[serde(default, deserialize_with = "zero")]
    pub new_conversation_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct McpServer {
    #[serde(default, deserialize_with = "zero")]
    pub name: String,
    #[serde(default, deserialize_with = "zero")]
    pub status: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct InitFrame {
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub model: String,
    #[serde(default, deserialize_with = "optional_strings")]
    pub tools: Option<Vec<String>>,
    #[serde(default, deserialize_with = "structures")]
    pub mcp_servers: Vec<McpServer>,
    #[serde(default, rename = "permissionMode", deserialize_with = "zero")]
    pub permission_mode: String,
    #[serde(default, deserialize_with = "strings")]
    pub capabilities: Vec<String>,
    #[serde(default, deserialize_with = "zero")]
    pub claude_code_version: String,
    #[serde(default, rename = "apiKeySource", deserialize_with = "zero")]
    pub api_key_source: String,
    #[serde(default, deserialize_with = "zero")]
    pub cwd: String,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct StatusFrame {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub compact_result: Option<String>,
    #[serde(default)]
    pub compact_error: Option<String>,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
}

impl StatusFrame {
    pub fn compacting(&self) -> bool {
        self.status.as_deref() == Some(STATUS_COMPACTING)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SessionStateFrame {
    #[serde(default, deserialize_with = "zero")]
    pub state: String,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SystemNotice {
    #[serde(default, deserialize_with = "zero")]
    pub subtype: String,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TaskUsage {
    #[serde(default, deserialize_with = "zero")]
    pub total_tokens: i64,
    #[serde(default, deserialize_with = "zero")]
    pub tool_uses: i64,
    #[serde(default, deserialize_with = "zero")]
    pub duration_ms: i64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TaskStartedFrame {
    #[serde(default, deserialize_with = "zero")]
    pub task_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub description: String,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub tool_use_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub task_type: String,
    #[serde(default, deserialize_with = "zero")]
    pub subagent_type: String,
    #[serde(default)]
    pub is_backgrounded: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TaskProgressFrame {
    #[serde(default, deserialize_with = "zero")]
    pub task_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub description: String,
    #[serde(default, deserialize_with = "structure")]
    pub usage: TaskUsage,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub tool_use_id: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TaskNotificationFrame {
    #[serde(default, deserialize_with = "zero")]
    pub task_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub status: String,
    #[serde(default, deserialize_with = "zero")]
    pub output_file: String,
    #[serde(default, deserialize_with = "zero")]
    pub summary: String,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub tool_use_id: String,
    #[serde(default)]
    pub usage: Option<TaskUsage>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TaskPatch {
    #[serde(default, deserialize_with = "zero")]
    pub status: String,
    #[serde(default, deserialize_with = "zero")]
    pub description: String,
    #[serde(default)]
    pub end_time: Option<i64>,
    #[serde(default, deserialize_with = "zero")]
    pub error: String,
    #[serde(default)]
    pub is_backgrounded: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TaskUpdatedFrame {
    #[serde(default, deserialize_with = "zero")]
    pub task_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub session_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub uuid: String,
    #[serde(default, deserialize_with = "structure")]
    pub patch: TaskPatch,
}

impl TaskUpdatedFrame {
    pub fn terminal(&self) -> bool {
        terminal_task_status(&self.patch.status)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct CanUseToolRequest {
    #[serde(default, deserialize_with = "zero")]
    pub tool_name: String,
    #[serde(default, deserialize_with = "raw")]
    pub input: Raw,
    #[serde(default, deserialize_with = "raw")]
    pub permission_suggestions: Raw,
    #[serde(default, deserialize_with = "zero")]
    pub blocked_path: String,
    #[serde(default, deserialize_with = "zero")]
    pub decision_reason: String,
    #[serde(default, deserialize_with = "zero")]
    pub title: String,
    #[serde(default, deserialize_with = "zero")]
    pub display_name: String,
    #[serde(default, deserialize_with = "zero")]
    pub description: String,
    #[serde(default, deserialize_with = "zero")]
    pub tool_use_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub agent_id: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct HookInput {
    #[serde(default, deserialize_with = "zero")]
    pub hook_event_name: String,
    #[serde(default, deserialize_with = "zero")]
    pub tool_name: String,
    #[serde(default, deserialize_with = "zero")]
    pub tool_use_id: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct HookCallbackRequest {
    #[serde(default, deserialize_with = "zero")]
    pub callback_id: String,
    #[serde(default, deserialize_with = "zero")]
    pub tool_use_id: String,
    #[serde(default, deserialize_with = "structure")]
    pub input: HookInput,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct McpMessageRequest {
    #[serde(default, deserialize_with = "zero")]
    pub server_name: String,
    #[serde(default, deserialize_with = "raw")]
    pub message: Raw,
}
