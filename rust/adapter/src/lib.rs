mod answer;
mod contract;
mod error;
pub mod gojson;
pub mod gotime;
pub mod journal;
pub mod jsonrpc;
pub mod memory;
pub mod process;
mod prompt;
mod quote_table;
mod refuse;
pub mod runtime;
pub mod subscriber;
#[cfg(feature = "testkit")]
pub mod testkit;
mod transcript;

use oxap_protocol::{
    CompactionPolicy, Participant, ReasoningLevel, RunId, SessionId, ToolDefinition,
    ToolSourceAttachment,
};
use serde_json::Value;

pub use answer::{index_input_answers, validate_input_answer};
pub use contract::*;
pub use error::*;
pub use prompt::{message_text, run_to_terminal, RunError, RunErrorKind, RunOutcome};
pub use refuse::*;
pub use transcript::{transcript_page, transcript_tail, TranscriptItem};

#[derive(Clone, Debug, Default)]
pub struct OpenRequest {
    pub tool_choice: Option<Box<serde_json::value::RawValue>>,
    pub skill_choice: Option<oxap_protocol::SkillChoice>,
    pub message: Option<oxap_protocol::OpenMessage>,
    pub session_id: SessionId,
    pub participant: Participant,
    pub metadata: serde_json::Map<String, Value>,
    pub tool_sources: Vec<ToolSourceAttachment>,
    pub tools: Vec<ToolDefinition>,
    pub allow_degraded_features: Vec<String>,
    pub reopen: bool,
    pub withdraw_held: Vec<RunId>,
    pub native_session_id: String,
    pub bound_model_id: String,
    pub reasoning_level: ReasoningLevel,
    pub compaction_policy: Option<CompactionPolicy>,
    pub adopted: bool,
}

impl OpenRequest {
    pub fn allows_degraded(&self, key: &str) -> bool {
        self.allow_degraded_features
            .iter()
            .any(|allowed| allowed == key)
    }
}
