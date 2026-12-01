use oxap_provider::ToolCall;

pub const REJECTED: &str = "Tool execution rejected by user";

pub trait Gate: Send + Sync {
    fn approves(&self, call: &ToolCall) -> bool;
}
