use crate::Compaction;
use oxap_provider::{AssistantContent, Message, ToolCall, ToolResult, Usage};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Termination {
    #[default]
    Clean,
    MaxTurns,
    Cancelled,
}

impl Termination {
    pub fn as_str(self) -> &'static str {
        match self {
            Termination::Clean => "",
            Termination::MaxTurns => "max_turns",
            Termination::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunResult {
    pub messages: Vec<Message>,
    pub final_message: AssistantContent,
    pub turns: usize,
    pub usage: Usage,
    pub termination: Termination,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToolUsage {
    pub raw_bytes: u64,
    pub returned_bytes: u64,
    pub estimated_tokens: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    AgentStart,
    TurnStart,
    TextDelta(String),
    ReasoningDelta(String),
    ReplyEnd(Usage),
    MessageStart(Message),
    MessageEnd {
        message: Message,
        steering: bool,
    },
    ToolCallGated(ToolCall),
    ToolCallRequested(ToolCall),
    ToolCallResolved {
        call: ToolCall,
        result: ToolResult,
        usage: ToolUsage,
    },
    ToolCallRefused {
        call: ToolCall,
        result: ToolResult,
        usage: ToolUsage,
    },
    ContextUsage(u64),
    ToolCallCancelled {
        call: ToolCall,
        result: ToolResult,
    },
    TurnEnd(AssistantContent),
    CompactionStart,
    CompactionEnd(Compaction),
    AgentEnd(RunResult),
    RunFailed(String),
}

impl Event {
    pub fn kind(&self) -> &'static str {
        match self {
            Event::AgentStart => "agent_start",
            Event::TurnStart => "turn_start",
            Event::TextDelta(_) => "text_delta",
            Event::ReasoningDelta(_) => "reasoning_delta",
            Event::ReplyEnd(_) => "reply_end",
            Event::MessageStart(_) => "message_start",
            Event::MessageEnd { .. } => "message_end",
            Event::ToolCallGated(_) => "tool_call_gated",
            Event::ToolCallRequested(_) => "tool_call_requested",
            Event::ToolCallResolved { .. } => "tool_call_resolved",
            Event::ToolCallRefused { .. } => "tool_call_refused",
            Event::ToolCallCancelled { .. } => "tool_call_cancelled",
            Event::ContextUsage(_) => "context_usage",
            Event::TurnEnd(_) => "turn_end",
            Event::CompactionStart => "compaction_start",
            Event::CompactionEnd(_) => "compaction_end",
            Event::AgentEnd(_) => "agent_end",
            Event::RunFailed(_) => "run_failed",
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Event::AgentEnd(_) | Event::RunFailed(_))
    }
}
