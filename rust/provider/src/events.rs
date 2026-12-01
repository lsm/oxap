use crate::types::{StopReason, TextPart, ThinkingPart, ToolCall, Usage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Start,
    TextStart,
    TextDelta,
    TextEnd,
    ThinkingStart,
    ThinkingDelta,
    ThinkingEnd,
    ToolCallStart,
    ToolCallDelta,
    ToolCallEnd,
    Done,
    Error,
    Keepalive,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Start => "start",
            EventKind::TextStart => "text_start",
            EventKind::TextDelta => "text_delta",
            EventKind::TextEnd => "text_end",
            EventKind::ThinkingStart => "thinking_start",
            EventKind::ThinkingDelta => "thinking_delta",
            EventKind::ThinkingEnd => "thinking_end",
            EventKind::ToolCallStart => "toolcall_start",
            EventKind::ToolCallDelta => "toolcall_delta",
            EventKind::ToolCallEnd => "toolcall_end",
            EventKind::Done => "done",
            EventKind::Error => "error",
            EventKind::Keepalive => "keepalive",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssistantBlock {
    Text(TextPart),
    Thinking(ThinkingPart),
    ToolCall(ToolCall),
}

#[derive(Clone, Debug, PartialEq)]
pub struct AssistantMessage {
    pub content: Vec<AssistantBlock>,
    pub api: String,
    pub provider: String,
    pub model: String,
    pub usage: Usage,
    pub stop_reason: StopReason,
    pub timestamp: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Start {
        partial: AssistantMessage,
    },
    TextStart {
        content_index: usize,
        partial: AssistantMessage,
    },
    TextDelta {
        content_index: usize,
        delta: String,
        partial: AssistantMessage,
    },
    TextEnd {
        content_index: usize,
        text: String,
        partial: AssistantMessage,
    },
    ThinkingStart {
        content_index: usize,
        partial: AssistantMessage,
    },
    ThinkingDelta {
        content_index: usize,
        delta: String,
        partial: AssistantMessage,
    },
    ThinkingEnd {
        content_index: usize,
        thinking: String,
        partial: AssistantMessage,
    },
    ToolCallStart {
        content_index: usize,
        id: String,
        name: String,
        partial: AssistantMessage,
    },
    ToolCallDelta {
        content_index: usize,
        delta: String,
        partial: AssistantMessage,
    },
    ToolCallEnd {
        content_index: usize,
        tool_call: ToolCall,
        partial: AssistantMessage,
    },
    Done {
        message: AssistantMessage,
    },
    Error {
        reason: String,
    },
    Keepalive,
}

impl Event {
    pub fn kind(&self) -> EventKind {
        match self {
            Event::Start { .. } => EventKind::Start,
            Event::TextStart { .. } => EventKind::TextStart,
            Event::TextDelta { .. } => EventKind::TextDelta,
            Event::TextEnd { .. } => EventKind::TextEnd,
            Event::ThinkingStart { .. } => EventKind::ThinkingStart,
            Event::ThinkingDelta { .. } => EventKind::ThinkingDelta,
            Event::ThinkingEnd { .. } => EventKind::ThinkingEnd,
            Event::ToolCallStart { .. } => EventKind::ToolCallStart,
            Event::ToolCallDelta { .. } => EventKind::ToolCallDelta,
            Event::ToolCallEnd { .. } => EventKind::ToolCallEnd,
            Event::Done { .. } => EventKind::Done,
            Event::Error { .. } => EventKind::Error,
            Event::Keepalive => EventKind::Keepalive,
        }
    }
}
